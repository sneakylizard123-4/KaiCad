//! Application state and the `eframe` window adapter for KaiCad Studio.

use std::path::{Path, PathBuf};

use core::Point;
use core::sheet::{LabelType, SheetPin};
use core::symbol::PinType;
use eframe::egui::{self, Color32, RichText, TextureHandle, TextureOptions};
use pcb::{DrcReport, DrcSeverity, PcbDesign, run_drc};
use renderer::{
    BoardTransform, BoardView, Framebuffer, Renderer, RendererConfig, ViewMode, WindowConfig,
};
use uuid::Uuid;

use crate::demo::{blank_design, demo_design};
use crate::document::{DocumentError, save_design};
use crate::editor::{
    BoardSelection, NetEditError, RouteClick, RouteEditError, TrackEditor, footprint_board_bounds,
};
use crate::file_picker::{FilePicker, FilePickerRequest};
use crate::launcher::{LauncherDocumentKind, RecentDocuments, RecentProjects};
use crate::launcher_ui::{LauncherAssets, LauncherTool, bitmap_button};
use crate::project_tree::{ProjectTree, ProjectTreeEntryKind};
use crate::schematic::{
    NoConnectClick, SCHEMATIC_ZOOM_STEP, SchematicDocument, SchematicSelection, SchematicTool,
    SchematicTransform, WIRE_GRID, WireClick,
};
use crate::schematic_ui::{SchematicAction, SchematicAssets};
use crate::workspace::{GridSetting, LayerVisibility, Units};
use crate::{icons, theme};

/// Largest viewport side, in pixels, sent to the software rasterizer.
pub const MAX_VIEWPORT_SIDE: u32 = 2048;
const MIN_ZOOM: f64 = 0.25;
const MAX_ZOOM: f64 = 32.0;
const ZOOM_STEP: f64 = 1.25;
#[allow(dead_code)]
const MAX_LISTED_VIOLATIONS: usize = 100;
const ACCENT: Color32 = theme::ACCENT;
const ERROR_COLOR: Color32 = theme::ERROR;
#[allow(dead_code)]
const WARNING_COLOR: Color32 = theme::WARNING;
#[allow(dead_code)]
const OK_COLOR: Color32 = theme::SUCCESS;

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
}

/// Top-level document shown in Studio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioMode {
    Schematic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DockTab {
    Appearance,
    Properties,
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
        }
    }

    /// Start with a caller-supplied board.
    pub fn from_design(design: PcbDesign) -> Self {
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
        self.tool = tool;
        self.notice = match tool {
            StudioTool::Inspect => Notice::info(
                "Select tool: click a footprint, track or via. Arrow keys move by 0.5 mm.",
            ),
            StudioTool::Route => {
                Notice::info("Route tool: click a start point, then a destination.")
            }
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

    /// Handle a 2D viewport click at `point` in board millimetres.
    ///
    /// The first click sets a start, the second routes and commits copper. A
    /// failed attempt leaves the board and any pending start unchanged.
    pub fn route_at(&mut self, point: Point) -> Result<RouteClick, RouteEditError> {
        let result = if self.editor.pending_start().is_some() {
            self.editor.route_to(&mut self.design, point)
        } else {
            self.editor.begin_route(&self.design, point)
        };

        match result {
            Ok(click) => {
                match click {
                    RouteClick::Started => {
                        if let Some(start) = self.editor.pending_start() {
                            self.notice = Notice::info(format!(
                                "Start set at {:.2}, {:.2} mm. Click a destination.",
                                start.x, start.y
                            ));
                        }
                    }
                    RouteClick::Routed { tracks, vias } => {
                        self.revision = self.revision.wrapping_add(1);
                        self.report = run_drc(&self.design, &self.design.rules);
                        self.dirty = true;
                        let errors = self.report.count(DrcSeverity::Error);
                        self.notice = Notice {
                            text: format!(
                                "Routed {tracks} track(s) and {vias} via(s); {errors} DRC error(s)."
                            ),
                            kind: if errors == 0 { NoticeKind::Info } else { NoticeKind::Error },
                        };
                    }
                }
                Ok(click)
            }
            Err(error) => {
                self.notice = Notice::error(error.to_string());
                Err(error)
            }
        }
    }

    /// Cancel a pending route start.
    pub fn cancel_route(&mut self) {
        self.editor.cancel_route();
        self.notice = Notice::info("Route cancelled.");
    }

    /// Undo the most recent committed route.
    pub fn undo_edit(&mut self) -> bool {
        if !self.editor.undo(&mut self.design) {
            self.notice = Notice::info("Nothing to undo.");
            return false;
        }
        self.revision = self.revision.wrapping_add(1);
        self.report = run_drc(&self.design, &self.design.rules);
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
        self.dirty = true;
        self.notice = Notice::info("Redid the last board edit.");
        true
    }

    /// Currently selected board object.
    pub fn selection(&self) -> Option<BoardSelection> {
        self.editor.selection()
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

    /// Select a footprint by its index in the design.
    pub fn select_footprint(&mut self, index: usize) {
        let Some(footprint) = self.design.footprints.get(index) else {
            self.notice = Notice::error("That footprint is no longer on the board.");
            return;
        };
        let label = format!("Footprint {}", footprint.reference_designator);
        self.editor.select_footprint(index);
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
        BoardSelection::Footprint(index) => match design.footprints.get(index) {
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

#[allow(dead_code)]
fn draw_selection_overlay(
    ui: &egui::Ui,
    rect: egui::Rect,
    transform: BoardTransform,
    image: [u32; 2],
    design: &PcbDesign,
    selection: BoardSelection,
) {
    let scale_x = rect.width() as f64 / image[0].max(1) as f64;
    let scale_y = rect.height() as f64 / image[1].max(1) as f64;
    let to_screen = |point: Point| {
        let [x, y] = transform.board_to_pixel(point.x, point.y);
        rect.min + egui::vec2((x * scale_x) as f32, (y * scale_y) as f32)
    };
    let painter = ui.painter();
    let stroke = egui::Stroke::new(1.5_f32, ACCENT);

    match selection {
        BoardSelection::Footprint(index) => {
            let Some(footprint) = design.footprints.get(index) else {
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
            let stroke = egui::Stroke::new(2.5_f32, ACCENT);
            for segment in track.path.windows(2) {
                painter.line_segment([to_screen(segment[0]), to_screen(segment[1])], stroke);
            }
            for point in &track.path {
                painter.circle_filled(to_screen(*point), 2.5, ACCENT);
            }
        }
        BoardSelection::Via(id) => {
            let Some(via) = design.vias.iter().find(|via| via.id == id) else {
                return;
            };
            let center = to_screen(via.position);
            let radius = (via.diameter.max(0.0) / 2.0 * transform.scale() * scale_x) as f32;
            painter.circle_stroke(center, radius.max(4.0), stroke);
            painter.circle_filled(center, 2.0, ACCENT);
        }
    }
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
        }
    }

    fn action(self) -> &'static str {
        match self {
            Self::NewProject => "Create",
            Self::OpenProject | Self::OpenBoard | Self::OpenSchematic => "Open",
            Self::SaveBoard | Self::SaveSchematic => "Save",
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
    OpenProject(PathBuf),
    CreateProject(PathBuf),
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

/// Native KaiCad Studio window.
pub struct StudioApp {
    state: StudioState,
    mode: StudioMode,
    schematic: Option<SchematicDocument>,
    schematic_path_input: String,
    schematic_notice: Notice,
    schematic_property_component: Option<Uuid>,
    schematic_value_input: String,
    schematic_footprint_input: String,
    schematic_label_input: String,
    path_input: String,
    #[allow(dead_code)]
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
    units: Units,
    #[allow(dead_code)]
    new_net_input: String,
    dock_tab: DockTab,
    show_dock: bool,
    pointer_mm: Option<Point>,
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
            schematic_value_input: String::new(),
            schematic_footprint_input: String::new(),
            schematic_label_input: "NET".to_string(),
            path_input: String::new(),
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
            units: Units::Millimetres,
            new_net_input: String::new(),
            dock_tab: DockTab::Appearance,
            show_dock: true,
            pointer_mm: None,
        };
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
            let message = format!(
                "PCB editor is not available in this build. Open a .kicad_sch or .kicad_pro file instead: {}",
                path.display()
            );
            self.report_error(message);
            self.launcher_visible = true;
            self.editor_started = false;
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
        self.schematic.as_ref().is_some_and(SchematicDocument::dirty)
    }

    fn active_schematic_name(&self) -> String {
        self.schematic
            .as_ref()
            .and_then(SchematicDocument::path)
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled schematic".to_string())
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
        if !same_project {
            self.schematic = Some(SchematicDocument::empty());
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
        self.schematic_path_input.clear();
        self.clear_schematic_property_editor();
        self.mode = StudioMode::Schematic;
        self.launcher_visible = true;
        self.file_dialog = None;
        self.picker_request = None;
        self.pending_after_save = None;
        self.launcher_notice = Notice::info("Project closed.");
        self.schematic_notice = Notice::info("Project closed.");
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
                ProjectTreeEntryKind::SymbolLibraryTable
                | ProjectTreeEntryKind::FootprintLibraryTable => {
                    let name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string());
                    self.launcher_notice = Notice::info(format!(
                        "Loaded library table {name}. Library table editing is not implemented in KaiCad."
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
            LauncherAction::Launch(tool) => {
                let message = if tool == LauncherTool::Pcb {
                    "PCB editor is not available in this build (schematic-only port).".to_string()
                } else {
                    format!("{} is not implemented in KaiCad.", tool.title())
                };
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
            PendingAction::OpenSchematic(path) => self.open_schematic_now(path),
            PendingAction::OpenProject(path) => self.open_project_now(path),
            PendingAction::CreateProject(path) => self.create_project_now(path),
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
        let name = self.active_schematic_name();
        let response = egui::Modal::new(egui::Id::new("kaicad-unsaved-changes")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading("Unsaved changes");
            ui.add_space(4.0);
            ui.label(format!("The schematic \"{name}\" has unsaved changes."));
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

    #[allow(dead_code)]
    fn new_board(&mut self) {
        self.report_error("PCB editor is not available in this build. Use the schematic editor.");
        self.mode = StudioMode::Schematic;
        self.launch_editor();
    }

    #[allow(dead_code)]
    fn new_demo_board(&mut self) {
        self.new_board();
    }

    fn open_board(&mut self, path: PathBuf) {
        let message = format!(
            "PCB editor is not available in this build (schematic-only port). Open a .kicad_sch schematic instead: {}",
            path.display()
        );
        self.report_error(message);
        self.mode = StudioMode::Schematic;
        self.launcher_visible = true;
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
        self.schematic_path_input.clear();
        self.clear_schematic_property_editor();
        self.mode = StudioMode::Schematic;
        self.schematic_notice =
            Notice::info("New schematic created. Choose Wire and click points to draw a chain.");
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

    fn open_schematic_now(&mut self, path: PathBuf) {
        self.schematic_path_input = path.display().to_string();
        self.mode = StudioMode::Schematic;
        let mut document = self.schematic.take().unwrap_or_else(SchematicDocument::empty);
        match document.open_path(&path) {
            Ok(()) => {
                let preserved = document.warnings().len();
                self.schematic = Some(document);
                self.clear_schematic_property_editor();
                self.mode = StudioMode::Schematic;
                let mut text = format!("Opened {}", path.display());
                if preserved > 0 {
                    text.push_str(&format!("; {preserved} schematic construct(s) preserved"));
                }
                self.report_schematic_info(text);
                self.recent_documents.remember(LauncherDocumentKind::Schematic, &path);
                self.launch_editor();
            }
            Err(error) => {
                self.schematic = Some(document);
                self.mode = StudioMode::Schematic;
                self.report_error(error.to_string());
                if !self.launcher_visible {
                    self.editor_started = true;
                }
            }
        }
    }

    fn save_schematic_to(&mut self, path: PathBuf) -> bool {
        let result = match self.schematic.as_mut() {
            Some(document) => document.save_path(&path),
            None => return false,
        };
        match result {
            Ok(()) => {
                self.schematic_path_input = path.display().to_string();
                let notice = Notice::info(format!("Saved {}", path.display()));
                if self.launcher_visible {
                    self.launcher_notice = notice.clone();
                }
                self.schematic_notice = notice;
                self.recent_documents.remember(LauncherDocumentKind::Schematic, &path);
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

    fn save_board(&mut self, path: PathBuf) {
        if self.state.save_path(&path).is_ok() {
            self.path_input = path.display().to_string();
            self.recent_documents.remember(LauncherDocumentKind::Board, &path);
        }
    }

    fn save_current(&mut self) {
        if let Some(path) = self.state.path().map(Path::to_path_buf) {
            self.save_board(path);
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
                if mode == FileMode::SaveSchematic {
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
        let pending = if dialog.mode == FileMode::SaveSchematic {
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
            FileMode::SaveBoard => self.save_board(path),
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
        }
    }

    fn handle_input(&mut self, ctx: &egui::Context) {
        if self.dirty_prompt.is_some() {
            return;
        }
        let typing = ctx.wants_keyboard_input();
        let (save, open) = ctx.input_mut(|input| {
            (
                input.consume_key(egui::Modifiers::COMMAND, egui::Key::S),
                input.consume_key(egui::Modifiers::COMMAND, egui::Key::O),
            )
        });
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

        let (undo, redo) = if typing || self.file_dialog.is_some() {
            (false, false)
        } else {
            ctx.input_mut(|input| {
                (
                    input.consume_key(egui::Modifiers::COMMAND, egui::Key::Z),
                    input.consume_key(egui::Modifiers::COMMAND, egui::Key::Y),
                )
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

        if self.mode == StudioMode::Schematic && !typing && self.file_dialog.is_none() {
            let (select, wire, junction, no_connect, local_label, global_label, delete) = ctx
                .input(|input| {
                    (
                        input.key_pressed(egui::Key::V) && !input.modifiers.command,
                        input.key_pressed(egui::Key::W) && !input.modifiers.command,
                        input.key_pressed(egui::Key::J) && !input.modifiers.command,
                        input.key_pressed(egui::Key::Q) && !input.modifiers.command,
                        input.key_pressed(egui::Key::L) && !input.modifiers.command,
                        input.key_pressed(egui::Key::G) && !input.modifiers.command,
                        input.key_pressed(egui::Key::Delete),
                    )
                });
            if select {
                self.set_schematic_tool(SchematicTool::Select);
            }
            if wire {
                self.set_schematic_tool(SchematicTool::Wire);
            }
            if junction {
                self.set_schematic_tool(SchematicTool::Junction);
            }
            if no_connect {
                self.set_schematic_tool(SchematicTool::NoConnect);
            }
            if local_label {
                self.set_schematic_tool(SchematicTool::LocalLabel);
            }
            if global_label {
                self.set_schematic_tool(SchematicTool::GlobalLabel);
            }
            if delete
                && self.schematic.as_ref().is_some_and(|document| document.selection().is_some())
            {
                self.delete_schematic_selection();
            }
        }

        if self.mode == StudioMode::Schematic && !typing && self.file_dialog.is_none() {
            let (finish, backspace) = ctx.input_mut(|input| {
                (
                    input.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
                    input.consume_key(egui::Modifiers::NONE, egui::Key::Backspace),
                )
            });
            let pending_wire =
                self.schematic.as_ref().is_some_and(|document| document.pending_start().is_some());
            if finish && pending_wire {
                self.finish_schematic_wire();
            }
            if backspace && pending_wire {
                self.undo_schematic_wire_point();
            }
        }

        if !typing && self.file_dialog.is_none() {
            let (zoom_in, zoom_out, fit) = ctx.input(|input| {
                (
                    input.key_pressed(egui::Key::Plus) || input.key_pressed(egui::Key::Equals),
                    input.key_pressed(egui::Key::Minus),
                    input.key_pressed(egui::Key::Num0),
                )
            });
            let zoomable =
                self.mode == StudioMode::Schematic || self.state.view() == ViewMode::TwoD;
            if zoomable {
                if zoom_in {
                    self.zoom_active(SCHEMATIC_ZOOM_STEP);
                }
                if zoom_out {
                    self.zoom_active(1.0 / SCHEMATIC_ZOOM_STEP);
                }
                if fit {
                    self.fit_active();
                }
            }
        }

        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            if self.file_dialog.is_some() {
                self.file_dialog = None;
                self.pending_after_save = None;
            } else if self.mode == StudioMode::Schematic
                && self.schematic.as_ref().is_some_and(|doc| doc.pending_start().is_some())
            {
                self.cancel_schematic_wire();
            } else if self.mode == StudioMode::Schematic
                && self
                    .schematic
                    .as_ref()
                    .is_some_and(|document| document.tool() == SchematicTool::Wire)
            {
                self.set_schematic_tool(SchematicTool::Select);
            } else if self.mode == StudioMode::Schematic
                && self.schematic.as_ref().is_some_and(|document| document.selection().is_some())
            {
                if let Some(document) = self.schematic.as_mut() {
                    document.clear_selection();
                }
                self.clear_schematic_property_editor();
                self.schematic_notice = Notice::info("Schematic selection cleared.");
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

    fn zoom_active(&mut self, factor: f64) {
        if self.mode == StudioMode::Schematic {
            if let Some(document) = self.schematic.as_mut() {
                document.zoom_by(factor);
            }
        } else {
            self.state.zoom_by(factor);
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
        self.schematic_notice = Notice::info("Schematic wire cancelled.");
    }

    fn clear_schematic_property_editor(&mut self) {
        self.schematic_property_component = None;
        self.schematic_value_input.clear();
        self.schematic_footprint_input.clear();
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
                (component.id, value, footprint)
            })
        });
        match fields {
            Some((id, value, footprint)) => {
                if self.schematic_property_component != Some(id) {
                    self.schematic_property_component = Some(id);
                    self.schematic_value_input = value;
                    self.schematic_footprint_input = footprint;
                }
            }
            None => self.clear_schematic_property_editor(),
        }
    }

    fn set_schematic_tool(&mut self, tool: SchematicTool) {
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
            SchematicTool::Junction => Notice::info("Junction tool: click to place a junction."),
            SchematicTool::NoConnect => Notice::info(
                "No-connect tool: click to place a flag; click an existing flag to remove it.",
            ),
            SchematicTool::LocalLabel | SchematicTool::GlobalLabel => Notice::info(
                "Label tool: edit the label name in Properties, then click to place it.",
            ),
        };
    }

    fn finish_schematic_wire(&mut self) {
        let Some(document) = self.schematic.as_mut() else {
            return;
        };
        match document.finish_wire() {
            Ok(0) => {
                self.schematic_notice = Notice::info("Wire start discarded; no wire was added.")
            }
            Ok(segments) => {
                self.clear_schematic_property_editor();
                self.schematic_notice = Notice::info(format!(
                    "Added {segments} wire segment(s) in one edit. Click to start another wire."
                ));
            }
            Err(error) => self.schematic_notice = Notice::error(error.to_string()),
        }
    }

    fn undo_schematic_wire_point(&mut self) {
        let removed = self.schematic.as_mut().is_some_and(SchematicDocument::undo_last_wire_point);
        if removed {
            self.schematic_notice = Notice::info("Removed the last pending wire point.");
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
            SchematicTool::Select | SchematicTool::Wire => return,
        };
    }

    fn select_schematic_component(&mut self, id: Uuid) {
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
        let (has_value, has_footprint) = self
            .schematic
            .as_ref()
            .and_then(SchematicDocument::selected_component)
            .map(|component| {
                (
                    component.properties.iter().any(|property| property.name == "Value"),
                    component.properties.iter().any(|property| property.name == "Footprint"),
                )
            })
            .unwrap_or((false, false));
        if !has_value && !has_footprint {
            self.schematic_notice = Notice::error(
                "The selected component has no existing Value or Footprint field to edit.",
            );
            return;
        }
        let value = has_value.then_some(self.schematic_value_input.clone());
        let footprint = has_footprint.then_some(self.schematic_footprint_input.clone());
        let result = self.schematic.as_mut().map(|document| {
            document.set_selected_component_fields(value.as_deref(), footprint.as_deref())
        });
        self.schematic_notice = match result {
            Some(Ok(true)) => Notice::info("Updated component Value/Footprint fields."),
            Some(Ok(false)) => Notice::info("No component field changes to apply."),
            Some(Err(error)) => Notice::error(error.to_string()),
            None => Notice::error("No schematic is open."),
        };
    }

    fn delete_schematic_selection(&mut self) {
        let result = self.schematic.as_mut().map(SchematicDocument::delete_selected);
        self.schematic_notice = match result {
            Some(Ok(SchematicSelection::Wire(_))) => Notice::info("Deleted the selected wire."),
            Some(Ok(
                SchematicSelection::Junction(_)
                | SchematicSelection::NoConnect(_)
                | SchematicSelection::Label(_),
            )) => Notice::info("Deleted the selected schematic object."),
            Some(Ok(SchematicSelection::Component(_))) => {
                Notice::error("Component deletion is not available yet.")
            }
            Some(Err(error)) => Notice::error(error.to_string()),
            None => Notice::error("No schematic is open."),
        };
        self.clear_schematic_property_editor();
    }

    fn menu_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("kaicad-menu").show(ctx, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button("File", |ui| {
                    if ui.button("New schematic").clicked() {
                        self.new_schematic();
                    }
                    if ui.button("Open schematic…").clicked() {
                        self.open_schematic_dialog();
                    }
                    if ui
                        .add_enabled(
                            self.schematic
                                .as_ref()
                                .is_some_and(|document| document.path().is_some()),
                            egui::Button::new("Save schematic"),
                        )
                        .clicked()
                    {
                        self.save_schematic_current();
                    }
                    if ui.button("Save schematic as…").clicked() {
                        self.open_save_schematic_dialog();
                    }
                    ui.separator();
                    if ui.button("Quit").clicked() {
                        self.request_quit(ctx);
                    }
                });
                ui.menu_button("Edit", |ui| {
                    if self.mode == StudioMode::Schematic {
                        let can_undo =
                            self.schematic.as_ref().is_some_and(SchematicDocument::can_undo);
                        let can_redo =
                            self.schematic.as_ref().is_some_and(SchematicDocument::can_redo);
                        let pending = self
                            .schematic
                            .as_ref()
                            .map_or(0, |document| document.pending_points().len());
                        let undo_label = if pending > 1 {
                            "Undo wire point (Backspace)"
                        } else {
                            "Undo schematic edit (Ctrl+Z)"
                        };
                        if ui
                            .add_enabled(can_undo || pending > 1, egui::Button::new(undo_label))
                            .clicked()
                        {
                            if pending > 1 {
                                self.undo_schematic_wire_point();
                            } else {
                                self.undo_schematic();
                            }
                        }
                        if ui
                            .add_enabled(
                                can_redo,
                                egui::Button::new("Redo schematic edit (Ctrl+Y)"),
                            )
                            .clicked()
                        {
                            self.redo_schematic();
                        }
                        if ui
                            .add_enabled(pending > 0, egui::Button::new("Finish wire (Enter)"))
                            .clicked()
                        {
                            self.finish_schematic_wire();
                        }
                        if ui
                            .add_enabled(pending > 0, egui::Button::new("Cancel wire (Esc)"))
                            .clicked()
                        {
                            self.cancel_schematic_wire();
                        }
                    } else {
                        if ui
                            .add_enabled(
                                self.state.editor().can_undo(),
                                egui::Button::new("Undo board edit (Ctrl+Z)"),
                            )
                            .clicked()
                        {
                            self.state.undo_edit();
                        }
                        if ui
                            .add_enabled(
                                self.state.editor().can_redo(),
                                egui::Button::new("Redo board edit (Ctrl+Y)"),
                            )
                            .clicked()
                        {
                            self.state.redo_edit();
                        }
                        if ui
                            .add_enabled(
                                self.state.editor().pending_start().is_some(),
                                egui::Button::new("Cancel route (Esc)"),
                            )
                            .clicked()
                        {
                            self.state.cancel_route();
                        }
                        ui.separator();
                        let has_selection = self.state.selection().is_some();
                        if ui
                            .add_enabled(has_selection, egui::Button::new("Rotate 90° (Ctrl+R)"))
                            .clicked()
                        {
                            self.state.rotate_selection(1);
                        }
                        if ui
                            .add_enabled(has_selection, egui::Button::new("Flip footprint (F)"))
                            .clicked()
                        {
                            self.state.flip_selection();
                        }
                        if ui
                            .add_enabled(has_selection, egui::Button::new("Delete selection (Del)"))
                            .clicked()
                        {
                            self.state.delete_selection();
                        }
                    }
                });
                ui.menu_button("View", |ui| {
                    ui.label(RichText::new("Schematic editor").strong());
                    ui.separator();
                    if ui.button("Zoom in (+)").clicked() {
                        self.zoom_active(ZOOM_STEP);
                    }
                    if ui.button("Zoom out (-)").clicked() {
                        self.zoom_active(1.0 / ZOOM_STEP);
                    }
                    if ui.button("Fit (0)").clicked() {
                        self.fit_active();
                    }
                });
                ui.menu_button("Place", |ui| {
                    if self.mode == StudioMode::Schematic {
                        for (tool, label) in [
                            (SchematicTool::Wire, "Wire (W)"),
                            (SchematicTool::Junction, "Junction (J)"),
                            (SchematicTool::NoConnect, "No-connect flag (Q)"),
                            (SchematicTool::LocalLabel, "Local label (L)"),
                            (SchematicTool::GlobalLabel, "Global label (G)"),
                        ] {
                            if ui.button(label).clicked() {
                                self.set_schematic_tool(tool);
                            }
                        }
                    } else {
                        if ui.button("Track (R)").clicked() {
                            self.state.set_tool(StudioTool::Route);
                        }
                        ui.add_enabled_ui(false, |ui| {
                            let _ = ui.button("Footprint… (planned PCB-1)");
                            let _ = ui.button("Via (planned PCB-2)");
                        });
                    }
                });
                ui.menu_button("Inspect", |ui| {
                    if ui.button("Design rules checker (F5)").clicked() {
                        self.state.run_drc_checks();
                        self.dock_tab = DockTab::Properties;
                        self.show_dock = true;
                    }
                    if ui.button("Clear selection").clicked() {
                        if let Some(document) = self.schematic.as_mut() {
                            document.clear_selection();
                        }
                    }
                });
                ui.menu_button("Tools", |ui| {
                    if self.mode == StudioMode::Schematic {
                        ui.label("Schematic wire capture");
                        if ui.button("Cancel wire (Esc)").clicked() {
                            self.cancel_schematic_wire();
                        }
                        if ui.button("Fit schematic (0)").clicked() {
                            self.fit_active();
                        }
                    } else {
                        if ui
                            .selectable_label(self.state.tool() == StudioTool::Inspect, "Select")
                            .clicked()
                        {
                            self.state.set_tool(StudioTool::Inspect);
                        }
                        if ui
                            .selectable_label(
                                self.state.tool() == StudioTool::Route,
                                "Route tracks (R)",
                            )
                            .clicked()
                        {
                            if self.state.view() != ViewMode::TwoD {
                                self.state.set_status(
                                    "Switch to the 2D view to route tracks.",
                                    NoticeKind::Error,
                                );
                            } else {
                                self.state.set_tool(StudioTool::Route);
                            }
                        }
                        ui.separator();
                        if ui.button("Run DRC (F5)").clicked() {
                            self.state.run_drc_checks();
                        }
                    }
                });
                ui.menu_button("Preferences", |ui| {
                    ui.checkbox(&mut self.show_dock, "Show right-hand dock");
                    ui.checkbox(&mut self.grid.visible, "Show canvas grid");
                    if ui.button(format!("Units: {}", self.units.suffix())).clicked() {
                        self.units = self.units.toggled();
                    }
                    ui.separator();
                    if ui.button("Return to project manager").clicked() {
                        self.show_launcher();
                    }
                });
                ui.menu_button("Help", |ui| {
                    if ui.button("About KaiCad Studio").clicked() {
                        self.show_about = true;
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new("Studio · pre-alpha").weak().small());
                });
            });
        });
    }

    fn editor_toolbar(&mut self, ctx: &egui::Context) {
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
            | SchematicAction::PlaceJunctions
            | SchematicAction::PlaceNoConnectFlags
            | SchematicAction::PlaceNetLabels
            | SchematicAction::PlaceGlobalLabels
            | SchematicAction::RectangleSelection
            | SchematicAction::Properties
            | SchematicAction::EditValue
            | SchematicAction::Finish
            | SchematicAction::Refresh => true,
            _ => meta.supported,
        }
    }

    fn schematic_action_selected(&self, action: SchematicAction) -> bool {
        let tool =
            self.schematic.as_ref().map(SchematicDocument::tool).unwrap_or(SchematicTool::Select);
        match action {
            SchematicAction::ShowGrid => self.grid.visible,
            SchematicAction::Properties => self.show_dock,
            SchematicAction::RectangleSelection => tool == SchematicTool::Select,
            SchematicAction::DrawWires => tool == SchematicTool::Wire,
            SchematicAction::PlaceJunctions => tool == SchematicTool::Junction,
            SchematicAction::PlaceNoConnectFlags => tool == SchematicTool::NoConnect,
            SchematicAction::PlaceNetLabels => tool == SchematicTool::LocalLabel,
            SchematicAction::PlaceGlobalLabels => tool == SchematicTool::GlobalLabel,
            SchematicAction::Millimeters => self.units == Units::Millimetres,
            SchematicAction::Mils => self.units == Units::Mils,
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
            SchematicAction::ZoomIn => self.zoom_active(SCHEMATIC_ZOOM_STEP),
            SchematicAction::ZoomOut => self.zoom_active(1.0 / SCHEMATIC_ZOOM_STEP),
            SchematicAction::ZoomToFit | SchematicAction::ZoomToAllObjects => self.fit_active(),
            SchematicAction::ShowGrid => self.grid.visible = !self.grid.visible,
            SchematicAction::Millimeters => self.units = Units::Millimetres,
            SchematicAction::Mils => self.units = Units::Mils,
            SchematicAction::RectangleSelection => self.set_schematic_tool(SchematicTool::Select),
            SchematicAction::DrawWires => self.set_schematic_tool(SchematicTool::Wire),
            SchematicAction::PlaceJunctions => self.set_schematic_tool(SchematicTool::Junction),
            SchematicAction::PlaceNoConnectFlags => {
                self.set_schematic_tool(SchematicTool::NoConnect)
            }
            SchematicAction::PlaceNetLabels => self.set_schematic_tool(SchematicTool::LocalLabel),
            SchematicAction::PlaceGlobalLabels => {
                self.set_schematic_tool(SchematicTool::GlobalLabel)
            }
            SchematicAction::Properties => {
                self.show_dock = !self.show_dock;
                self.dock_tab = DockTab::Properties;
            }
            SchematicAction::EditValue => {
                if self.schematic.as_ref().and_then(SchematicDocument::selected_component).is_some()
                {
                    self.schematic_notice = Notice::info("Edit Value/Footprint in Properties.");
                    self.show_dock = true;
                    self.dock_tab = DockTab::Properties;
                } else {
                    self.schematic_notice = Notice::error("Select a component to edit its value.");
                }
            }
            SchematicAction::Finish => {
                if self.schematic.as_ref().is_some_and(|d| !d.pending_points().is_empty()) {
                    self.finish_schematic_wire();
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
                    if icons::button(ui, icons::Icon::Home, "Project manager").clicked() {
                        self.show_launcher();
                    }
                    ui.separator();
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
                            crate::schematic_ui::ToolbarEntry::Control(control) => {
                                let _ = ui
                                    .add_enabled(false, egui::Button::new(control.label()).small());
                            }
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let name = self
                            .schematic
                            .as_ref()
                            .and_then(SchematicDocument::path)
                            .and_then(Path::file_name)
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "Untitled schematic".to_string());
                        ui.label(RichText::new(name).color(theme::TEXT_MUTED).small());
                    });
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

    #[allow(dead_code)]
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

    fn schematic_selection_editor(&mut self, ui: &mut egui::Ui) {
        self.sync_schematic_property_editor();
        let selection = self.schematic.as_ref().and_then(SchematicDocument::selection);
        match selection {
            None => {
                ui.label(RichText::new("Select a component or wire on the canvas.").weak().small());
            }
            Some(SchematicSelection::Wire(id)) => {
                ui.heading("Selected wire");
                ui.label(RichText::new(format!("Wire {}", &id.simple().to_string()[..8])).strong());
                ui.label(
                    RichText::new("Delete removes this root-sheet wire and is undoable.")
                        .weak()
                        .small(),
                );
                if ui.button("Delete selected wire (Delete)").clicked() {
                    self.delete_schematic_selection();
                }
            }
            Some(SchematicSelection::Component(_)) => {
                let details = self.schematic.as_ref().and_then(|document| {
                    document.selected_component().map(|component| {
                        (
                            component.reference_designator.clone(),
                            component.library_id.clone(),
                            component.properties.iter().any(|property| property.name == "Value"),
                            component
                                .properties
                                .iter()
                                .any(|property| property.name == "Footprint"),
                        )
                    })
                });
                let Some((reference, library, has_value, has_footprint)) = details else {
                    return;
                };
                ui.heading("Selected component");
                ui.label(RichText::new(format!("Reference: {reference}")).strong());
                ui.label(RichText::new(library).weak().small());
                ui.label(
                    RichText::new("Reference editing and component deletion are deferred.")
                        .weak()
                        .small(),
                );
                let value_response = has_value.then(|| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.schematic_value_input)
                            .hint_text("Value")
                            .desired_width(f32::INFINITY),
                    )
                });
                if !has_value {
                    ui.label(RichText::new("Value field is not present.").weak().small());
                }
                let footprint_response = has_footprint.then(|| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.schematic_footprint_input)
                            .hint_text("Footprint")
                            .desired_width(f32::INFINITY),
                    )
                });
                if !has_footprint {
                    ui.label(RichText::new("Footprint field is not present.").weak().small());
                }
                let enter = ui.input(|input| input.key_pressed(egui::Key::Enter));
                let enter_apply = enter
                    && (value_response
                        .as_ref()
                        .is_some_and(|response| response.has_focus() || response.lost_focus())
                        || footprint_response
                            .as_ref()
                            .is_some_and(|response| response.has_focus() || response.lost_focus()));
                if ui
                    .add_enabled(has_value || has_footprint, egui::Button::new("Apply fields"))
                    .clicked()
                    || enter_apply
                {
                    self.apply_schematic_fields();
                }
                ui.label(
                    RichText::new("Apply updates both fields in one undoable edit.").weak().small(),
                );
            }
            Some(
                SchematicSelection::Junction(_)
                | SchematicSelection::NoConnect(_)
                | SchematicSelection::Label(_),
            ) => {
                ui.heading("Selected schematic object");
                ui.label(
                    RichText::new("Delete removes this root-sheet object and is undoable.")
                        .weak()
                        .small(),
                );
                if ui.button("Delete selected object (Delete)").clicked() {
                    self.delete_schematic_selection();
                }
            }
        }
    }

    fn schematic_inspector(&mut self, ui: &mut egui::Ui) {
        ui.heading("Schematic");
        let name = self
            .schematic
            .as_ref()
            .and_then(|document| document.path())
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Demo schematic".to_string());
        ui.label(RichText::new(name).strong().size(16.0));
        ui.label(RichText::new("KiCad .kicad_sch workspace").color(ACCENT).small());

        let zoom = self.schematic.as_ref().map(|document| document.view().zoom).unwrap_or(1.0);
        ui.horizontal(|ui| {
            if ui.small_button("−").on_hover_text("Zoom out (-)").clicked() {
                if let Some(document) = self.schematic.as_mut() {
                    document.zoom_by(1.0 / SCHEMATIC_ZOOM_STEP);
                }
            }
            ui.label(format!("{:.0}%", zoom * 100.0));
            if ui.small_button("+").on_hover_text("Zoom in (+)").clicked() {
                if let Some(document) = self.schematic.as_mut() {
                    document.zoom_by(SCHEMATIC_ZOOM_STEP);
                }
            }
            if ui.small_button("Fit").on_hover_text("Fit schematic (0)").clicked() {
                self.fit_active();
            }
        });
        ui.label(RichText::new("Wheel to zoom · drag to pan").weak().small());

        ui.separator();
        ui.heading("Document");
        ui.add(
            egui::TextEdit::singleline(&mut self.schematic_path_input)
                .hint_text("path to schematic.kicad_sch")
                .desired_width(f32::INFINITY),
        );
        ui.label(
            RichText::new("Schematics open and save as .kicad_sch; unknown nodes are retained.")
                .weak()
                .small(),
        );
        ui.horizontal(|ui| {
            if ui.button("Open").clicked() {
                let path = PathBuf::from(self.schematic_path_input.trim());
                if path.as_os_str().is_empty() {
                    self.schematic_notice = Notice::error("Enter a schematic path first.");
                } else {
                    self.open_schematic(path);
                }
            }
            if ui.button("Save").clicked() {
                let path = PathBuf::from(self.schematic_path_input.trim());
                if path.as_os_str().is_empty() {
                    self.open_save_schematic_dialog();
                } else {
                    self.save_schematic_to(path);
                }
            }
            if ui.button("Save as…").clicked() {
                self.open_save_schematic_dialog();
            }
            if ui.button("New").clicked() {
                self.new_schematic();
            }
        });

        ui.separator();
        let active_tool =
            self.schematic.as_ref().map(SchematicDocument::tool).unwrap_or(SchematicTool::Select);
        theme::dock_heading(ui, "Active tool");
        ui.horizontal_wrapped(|ui| {
            for (tool, label) in [
                (SchematicTool::Select, "Select (V)"),
                (SchematicTool::Wire, "Wire (W)"),
                (SchematicTool::Junction, "Junction (J)"),
                (SchematicTool::NoConnect, "No connect (Q)"),
                (SchematicTool::LocalLabel, "Label (L)"),
                (SchematicTool::GlobalLabel, "Global (G)"),
            ] {
                if ui.selectable_label(active_tool == tool, label).clicked() {
                    self.set_schematic_tool(tool);
                }
            }
        });
        if matches!(active_tool, SchematicTool::LocalLabel | SchematicTool::GlobalLabel) {
            ui.label("Label name");
            ui.add(
                egui::TextEdit::singleline(&mut self.schematic_label_input)
                    .hint_text("NET_NAME")
                    .desired_width(f32::INFINITY),
            );
        }
        ui.label(RichText::new("Esc cancel/clear · Delete selected object").weak().small());
        ui.separator();
        self.schematic_selection_editor(ui);
        ui.separator();
        ui.heading("Wire chain");
        let (wires, pending, can_undo, can_redo) = self
            .schematic
            .as_ref()
            .map(|document| {
                let wires = document.root_sheet().map_or(0, |sheet| sheet.wires.len());
                (
                    wires,
                    document.pending_points().to_vec(),
                    document.can_undo(),
                    document.can_redo(),
                )
            })
            .unwrap_or((0, Vec::new(), false, false));
        ui.label(format!("{wires} wire(s) on the root sheet"));
        ui.label(
            RichText::new(format!(
                "Click connected points; double-click or Enter finishes one edit. Grid: {WIRE_GRID:.2} mm; hold Shift to bypass."
            ))
            .weak()
            .small(),
        );
        if let Some(start) = pending.last() {
            ui.label(
                RichText::new(format!(
                    "{} pending point(s); last: {:.2}, {:.2} mm",
                    pending.len(),
                    start.x,
                    start.y
                ))
                .color(ACCENT),
            );
            ui.horizontal(|ui| {
                if ui.button("Finish (Enter)").clicked() {
                    self.finish_schematic_wire();
                }
                if ui.add_enabled(pending.len() > 1, egui::Button::new("Remove point")).clicked() {
                    self.undo_schematic_wire_point();
                }
            });
            if ui.button("Cancel wire (Esc)").clicked() {
                self.cancel_schematic_wire();
            }
        } else {
            ui.label(RichText::new("No uncommitted wire points.").weak().small());
        }
        ui.horizontal(|ui| {
            if ui.add_enabled(can_undo || pending.len() > 1, egui::Button::new("Undo")).clicked() {
                if pending.len() > 1 {
                    self.undo_schematic_wire_point();
                } else {
                    self.undo_schematic();
                }
            }
            if ui.add_enabled(can_redo, egui::Button::new("Redo")).clicked() {
                self.redo_schematic();
            }
        });
        ui.label(
            RichText::new(
                "Symbols are drawn as labeled bodies until schematic symbol graphics are modeled.",
            )
            .weak()
            .small(),
        );

        ui.separator();
        ui.heading("Schematic summary");
        let (sheets, components, labels, junctions, no_connects) = self
            .schematic
            .as_ref()
            .map(|document| {
                let root = document.root_sheet();
                (
                    document.data().sheets.len(),
                    document.data().components.len(),
                    root.map_or(0, |sheet| sheet.labels.len()),
                    root.map_or(0, |sheet| sheet.junctions.len()),
                    root.map_or(0, |sheet| sheet.no_connects.len()),
                )
            })
            .unwrap_or((0, 0, 0, 0, 0));
        egui::Grid::new("kaicad-schematic-summary").num_columns(2).spacing([14.0, 4.0]).show(
            ui,
            |ui| {
                ui.label("Sheets");
                ui.label(sheets.to_string());
                ui.end_row();
                ui.label("Components");
                ui.label(components.to_string());
                ui.end_row();
                ui.label("Labels");
                ui.label(labels.to_string());
                ui.end_row();
                ui.label("Junctions");
                ui.label(junctions.to_string());
                ui.end_row();
                ui.label("No-connects");
                ui.label(no_connects.to_string());
                ui.end_row();
            },
        );

        if let Some(document) = self.schematic.as_ref() {
            if !document.warnings().is_empty() {
                ui.separator();
                ui.heading("Preserved constructs");
                for warning in document.warnings().iter().take(5) {
                    ui.label(RichText::new(warning).weak().small());
                }
            }
        }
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
                    Some(path) => self.save_board(path),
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
        });

        if self.state.tool() == StudioTool::Route {
            ui.label(
                RichText::new("Click a pad, same-net copper or free point, then a destination.")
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
                let response = ui.add(
                    egui::TextEdit::singleline(&mut self.new_net_input)
                        .hint_text("New net name")
                        .desired_width(125.0),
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

            if let Some(start) = pending {
                ui.label(
                    RichText::new(format!("Start: {:.2}, {:.2} mm", start.x, start.y))
                        .color(ACCENT),
                );
                if ui.button("Cancel route").clicked() {
                    self.state.cancel_route();
                }
            } else {
                ui.label(RichText::new("No start point set.").weak().small());
            }
            ui.label(
                RichText::new("Routes commit immediately and run DRC before applying.")
                    .weak()
                    .small(),
            );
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

    #[allow(dead_code)]
    fn selection_section(&mut self, ui: &mut egui::Ui) {
        ui.heading("Selection");
        let Some(selection) = self.state.selection() else {
            ui.label(RichText::new("Click a footprint, track or via to select it.").weak().small());
            ui.label(RichText::new("Arrow keys move the selection by 0.5 mm.").weak().small());
            return;
        };
        let (title, detail) = selection_summary(self.state.design(), selection);
        ui.label(RichText::new(title).strong());
        ui.label(RichText::new(detail).weak().small());
        ui.horizontal(|ui| {
            if ui.button("Rotate 90° (Ctrl+R)").clicked() {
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
        let report = self.state.report();
        let errors = report.count(DrcSeverity::Error);
        let warnings = report.count(DrcSeverity::Warning);
        let (label, color) = if errors > 0 {
            (format!("{errors} error(s), {warnings} warning(s)"), ERROR_COLOR)
        } else if warnings > 0 {
            (format!("{warnings} warning(s)"), WARNING_COLOR)
        } else {
            ("Clean".to_string(), OK_COLOR)
        };
        ui.label(RichText::new(label).color(color).strong());

        if report.violations.is_empty() {
            ui.label(RichText::new("No violations.").weak().small());
            return;
        }

        let mut focus_location = None;
        for violation in report.violations.iter().take(MAX_LISTED_VIOLATIONS) {
            let color = match violation.severity {
                DrcSeverity::Error => ERROR_COLOR,
                DrcSeverity::Warning => WARNING_COLOR,
            };
            let severity = match violation.severity {
                DrcSeverity::Error => "error",
                DrcSeverity::Warning => "warning",
            };
            ui.label(
                RichText::new(format!("{severity} · {}", violation.rule_id))
                    .color(color)
                    .small()
                    .strong(),
            );
            ui.label(RichText::new(&violation.message).small());
            if let Some(location) = violation.location {
                if ui
                    .small_button(format!("Go to {:.2}, {:.2} mm", location.x, location.y))
                    .on_hover_text("Centre the PCB canvas on this violation")
                    .clicked()
                {
                    focus_location = Some(location);
                }
            }
            ui.add_space(4.0);
        }
        if report.violations.len() > MAX_LISTED_VIOLATIONS {
            ui.label(
                RichText::new(format!(
                    "… and {} more violation(s)",
                    report.violations.len() - MAX_LISTED_VIOLATIONS
                ))
                .weak()
                .small(),
            );
        }
        if let Some(location) = focus_location {
            self.state.focus_board_point(location);
        }
    }

    fn right_panel(&mut self, ctx: &egui::Context) {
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

        if !self.show_dock {
            return;
        }
        egui::SidePanel::right("kicad-right-dock")
            .resizable(true)
            .default_width(278.0)
            .width_range(230.0..=390.0)
            .frame(theme::dock_frame())
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.dock_tab, DockTab::Appearance, "Appearance");
                    ui.selectable_value(&mut self.dock_tab, DockTab::Properties, "Properties");
                });
                ui.separator();
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    match self.dock_tab {
                        DockTab::Appearance => self.schematic_appearance(ui),
                        DockTab::Properties => {
                            self.schematic_inspector(ui);
                            ui.separator();
                            self.schematic_components(ui);
                        }
                    }
                    ui.add_space(12.0);
                });
            });
    }

    #[allow(dead_code)]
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

    fn schematic_appearance(&mut self, ui: &mut egui::Ui) {
        theme::dock_heading(ui, "Appearance");
        ui.checkbox(&mut self.grid.visible, "Show grid");
        ui.label(RichText::new("Schematic grid: 1.27 mm (50 mil)").weak().small());
        ui.separator();
        ui.label(RichText::new("Canvas theme").strong());
        ui.label("KiCad Default");
        ui.label(RichText::new("Light worksheet with KiCad 10 schematic colours.").weak().small());
        if let Some(document) = self.schematic.as_ref() {
            let root = document.root_sheet();
            ui.separator();
            ui.label(format!("{} component(s)", document.data().components.len()));
            ui.label(format!("{} wire(s)", root.map_or(0, |sheet| sheet.wires.len())));
            ui.label(format!("{} junction(s)", root.map_or(0, |sheet| sheet.junctions.len())));
            ui.label(format!("{} label(s)", root.map_or(0, |sheet| sheet.labels.len())));
        }
    }

    fn schematic_components(&mut self, ui: &mut egui::Ui) {
        theme::dock_heading(ui, "Components");
        let mut requested_selection = None;
        let Some(document) = self.schematic.as_ref() else {
            ui.label(RichText::new("No schematic open.").weak());
            return;
        };
        for component in &document.data().components {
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
                    if let Some(point) = self.pointer_mm {
                        ui.label(
                            RichText::new(format!(
                                "X {}  Y {}",
                                self.units.format(point.x),
                                self.units.format(point.y)
                            ))
                            .monospace()
                            .small(),
                        );
                        ui.separator();
                    }
                    let notice = if self.mode == StudioMode::Schematic {
                        &self.schematic_notice
                    } else {
                        self.state.notice()
                    };
                    let color = match notice.kind {
                        NoticeKind::Info => ui.visuals().text_color(),
                        NoticeKind::Error => ERROR_COLOR,
                    };
                    ui.label(RichText::new(&notice.text).color(color).small());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(self.units.suffix()).weak().small());
                        ui.separator();
                        let zoom = if self.mode == StudioMode::Schematic {
                            self.schematic
                                .as_ref()
                                .map(|document| document.view().zoom)
                                .unwrap_or(1.0)
                        } else {
                            self.state.board_view().zoom
                        };
                        ui.label(
                            RichText::new(format!("Zoom {:.0}%", zoom * 100.0)).weak().small(),
                        );
                        ui.separator();
                        let grid_label = if self.mode == StudioMode::Schematic {
                            format!("{WIRE_GRID} mm")
                        } else {
                            self.grid.label()
                        };
                        ui.label(RichText::new(format!("Grid {grid_label}")).weak().small());
                    });
                });
            },
        );
    }

    fn central_panel(&mut self, ctx: &egui::Context) {
        self.schematic_canvas(ctx);
    }

    fn schematic_canvas(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            let available = ui.available_size();
            if available.x < 2.0 || available.y < 2.0 {
                return;
            }
            let size = [available.x as f64, available.y as f64];
            let (rect, response) =
                ui.allocate_exact_size(available, egui::Sense::click_and_drag());
            let schematic_tool = self
                .schematic
                .as_ref()
                .map(SchematicDocument::tool)
                .unwrap_or(SchematicTool::Select);
            let response = response.on_hover_cursor(if schematic_tool == SchematicTool::Select {
                egui::CursorIcon::Grab
            } else {
                egui::CursorIcon::Crosshair
            });

            if response.dragged_by(egui::PointerButton::Middle)
                || (schematic_tool == SchematicTool::Select
                    && response.dragged_by(egui::PointerButton::Primary))
            {
                let delta = ui.input(|input| input.pointer.delta());
                let transform = self.schematic.as_ref().and_then(|document| {
                    SchematicTransform::for_view(
                        document.data(),
                        size[0],
                        size[1],
                        document.view(),
                    )
                });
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

            self.pointer_mm = None;
            if let (Some(transform), Some(pointer)) = (transform, response.hover_pos()) {
                let local = pointer - rect.min;
                let [x, y] = transform.screen_to_schematic(local.x as f64, local.y as f64);
                self.pointer_mm = Some(Point::new(x, y));
            }

            match (&self.schematic, transform) {
                (Some(document), Some(transform)) => {
                    draw_schematic(ui, rect, transform, document, self.grid.visible);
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

            if let (Some(document), Some(transform)) = (self.schematic.as_ref(), transform) {
                if let Some(start) = document.pending_start() {
                    let map = |point: Point| {
                        let [x, y] = transform.schematic_to_screen(point.x, point.y);
                        rect.min + egui::vec2(x as f32, y as f32)
                    };
                    let stroke = egui::Stroke::new(1.5_f32, ACCENT);
                    for segment in document.pending_points().windows(2) {
                        ui.painter().line_segment([map(segment[0]), map(segment[1])], stroke);
                    }
                    for point in document.pending_points() {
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
                    if let Some(pointer) = response.hover_pos() {
                        let local = pointer - rect.min;
                        let [hover_x, hover_y] = transform.screen_to_schematic(
                            local.x as f64,
                            local.y as f64,
                        );
                        let snap_to_grid = !ui.input(|input| input.modifiers.shift);
                        if let Ok(end_point) = document.resolve_wire_point(
                            Point::new(hover_x, hover_y),
                            snap_to_grid,
                        ) {
                            ui.painter().line_segment(
                                [screen, map(end_point)],
                                egui::Stroke::new(1.0_f32, ACCENT),
                            );
                        }
                    }
                }
            }

            let double_click_tool = self.schematic.as_ref().map(SchematicDocument::tool);
            if response.double_clicked()
                && double_click_tool.is_some_and(|tool| tool != SchematicTool::Select)
            {
                if double_click_tool == Some(SchematicTool::Wire) {
                    self.finish_schematic_wire();
                } else {
                    self.set_schematic_tool(SchematicTool::Select);
                }
            } else if response.clicked() {
                if let (Some(transform), Some(pointer)) =
                    (transform, response.interact_pointer_pos())
                {
                    let local = pointer - rect.min;
                    let [x, y] = transform
                        .screen_to_schematic(local.x as f64, local.y as f64);
                    let mut placement = None;
                    if let Some(document) = self.schematic.as_mut() {
                        match document.tool() {
                            SchematicTool::Select => {
                                let selected = document.select_at(
                                    Point::new(x, y),
                                    6.0 / transform.scale(),
                                );
                                let text = match selected {
                                    Some(SchematicSelection::Component(_)) => document
                                        .selected_component()
                                        .map(|component| {
                                            format!("Selected {}.", component.reference_designator)
                                        })
                                        .unwrap_or_else(|| "Selected component.".to_string()),
                                    Some(SchematicSelection::Wire(id)) => {
                                        format!("Selected wire {}.", &id.simple().to_string()[..8])
                                    }
                                    Some(
                                        SchematicSelection::Junction(_)
                                        | SchematicSelection::NoConnect(_)
                                        | SchematicSelection::Label(_),
                                    ) => "Selected schematic object.".to_string(),
                                    None => "Schematic selection cleared.".to_string(),
                                };
                                self.schematic_notice = Notice::info(text);
                                ctx.request_repaint();
                            }
                            SchematicTool::Wire => {
                                let snap_to_grid = !ui.input(|input| input.modifiers.shift);
                                let result =
                                    document.wire_click(Point::new(x, y), snap_to_grid);
                                self.schematic_notice = match result {
                                    Ok(WireClick::Started) => document
                                        .pending_start()
                                        .map(|start| {
                                            Notice::info(format!(
                                                "Wire start set at {:.2}, {:.2} mm. Click the next point.",
                                                start.x, start.y
                                            ))
                                        })
                                        .unwrap_or_else(|| Notice::error("Wire start was not set.")),
                                    Ok(WireClick::Continued) => Notice::info(
                                        "Wire point added. Continue, or double-click/Enter to finish.",
                                    ),
                                    Ok(WireClick::Added) => {
                                        Notice::info("Wire added. Click another start point.")
                                    }
                                    Err(error) => Notice::error(error.to_string()),
                                };
                            }
                            SchematicTool::Junction
                            | SchematicTool::NoConnect
                            | SchematicTool::LocalLabel
                            | SchematicTool::GlobalLabel => {
                                placement = Some(Point::new(x, y));
                            }
                        }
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
                return;
            }
        }
        self.handle_input(ctx);
        self.menu_bar(ctx);
        self.editor_toolbar(ctx);
        self.left_panel(ctx);
        self.right_panel(ctx);
        self.status_bar(ctx);
        self.central_panel(ctx);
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
) {
    let painter = ui.painter().with_clip_rect(rect);
    for violation in &report.violations {
        let Some(location) = violation.location else {
            continue;
        };
        let [pixel_x, pixel_y] = transform.board_to_pixel(location.x, location.y);
        let center = rect.min
            + egui::vec2(
                pixel_x as f32 / image[0].max(1) as f32 * rect.width(),
                pixel_y as f32 / image[1].max(1) as f32 * rect.height(),
            );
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
}

fn resolve_schematic_symbol<'a>(
    data: &'a core::project::SchematicData,
    component: &core::component::Component,
) -> Option<&'a core::Symbol> {
    let key = component.cache_lib_id();
    data.symbols.iter().find(|s| s.name == key || s.name == component.library_id)
}

fn symbol_graphic_applies(
    style: &core::symbol::SymbolGraphicStyle,
    component: &core::component::Component,
) -> bool {
    (style.unit == 0 || component.placement.unit == 0 || style.unit == component.placement.unit)
        && (style.body_style == 0
            || component.placement.body_style == 0
            || style.body_style == component.placement.body_style)
}

fn symbol_pin_applies(pin: &core::Pin, component: &core::component::Component) -> bool {
    (pin.unit == 0 || component.placement.unit == 0 || pin.unit == component.placement.unit)
        && (pin.body_style == 0
            || component.placement.body_style == 0
            || pin.body_style == component.placement.body_style)
}

fn schematic_symbol_bounds(
    component: &core::component::Component,
    symbol: &core::Symbol,
) -> Option<[f64; 4]> {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut push = |p: Point| {
        if let Some(tp) = component.placement.transform_library_point(p) {
            min_x = min_x.min(tp.x);
            min_y = min_y.min(tp.y);
            max_x = max_x.max(tp.x);
            max_y = max_y.max(tp.y);
        }
    };
    let mut saw = false;
    for g in &symbol.graphics {
        if !symbol_graphic_applies(g.style(), component) {
            continue;
        }
        saw = true;
        match g {
            core::symbol::SymbolGraphic::Rectangle { start, end, .. } => {
                push(*start);
                push(*end);
                push(Point::new(start.x, end.y));
                push(Point::new(end.x, start.y));
            }
            core::symbol::SymbolGraphic::Circle { center, radius, .. } => {
                push(Point::new(center.x - *radius, center.y - *radius));
                push(Point::new(center.x + *radius, center.y + *radius));
            }
            core::symbol::SymbolGraphic::Polyline { points, .. } => {
                for p in points {
                    push(*p);
                }
            }
        }
    }
    for pin in &symbol.pins {
        if !symbol_pin_applies(pin, component) {
            continue;
        }
        if let Some(c) = component.placement.pin_connection(pin) {
            saw = true;
            push(c);
        }
        if let Some(r) = component.placement.pin_root(pin) {
            saw = true;
            push(r);
        }
    }
    if !saw || !min_x.is_finite() {
        return None;
    }
    Some([min_x, min_y, max_x, max_y])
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

fn draw_symbol_component(
    painter: &egui::Painter,
    origin: egui::Pos2,
    transform: &SchematicTransform,
    component: &core::component::Component,
    symbol: &core::Symbol,
    selected: bool,
    selection_color: Color32,
) {
    let map = |p: Point| {
        let [x, y] = transform.schematic_to_screen(p.x, p.y);
        egui::pos2(origin.x + x as f32, origin.y + y as f32)
    };
    let stroke_color = if selected { selection_color } else { theme::schematic::COMPONENT_OUTLINE };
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
                    let fill = match style.fill {
                        core::symbol::SymbolFill::Background => {
                            Color32::from_rgba_unmultiplied(255, 255, 194, 120)
                        }
                        core::symbol::SymbolFill::Outline => {
                            Color32::from_rgba_unmultiplied(132, 0, 0, 40)
                        }
                        core::symbol::SymbolFill::None => Color32::TRANSPARENT,
                    };
                    if fill != Color32::TRANSPARENT {
                        painter.rect_filled(rect, 0.0, fill);
                    }
                    painter.rect_stroke(rect, 0.0, stroke, egui::StrokeKind::Inside);
                }
            }
            core::symbol::SymbolGraphic::Polyline { points, .. } => {
                let pts: Vec<egui::Pos2> = points
                    .iter()
                    .filter_map(|p| component.placement.transform_library_point(*p).map(map))
                    .collect();
                for seg in pts.windows(2) {
                    painter.line_segment([seg[0], seg[1]], stroke);
                }
            }
            core::symbol::SymbolGraphic::Circle { center, radius, style } => {
                if let Some(c) = component.placement.transform_library_point(*center) {
                    let r = (*radius * transform.scale()).abs() as f32;
                    let fill = match style.fill {
                        core::symbol::SymbolFill::Background => {
                            Color32::from_rgba_unmultiplied(255, 255, 194, 120)
                        }
                        core::symbol::SymbolFill::Outline => {
                            Color32::from_rgba_unmultiplied(132, 0, 0, 40)
                        }
                        core::symbol::SymbolFill::None => Color32::TRANSPARENT,
                    };
                    if fill != Color32::TRANSPARENT {
                        painter.circle_filled(map(c), r, fill);
                    }
                    painter.circle_stroke(map(c), r, stroke);
                }
            }
        }
    }

    // pins
    let pin_font = crate::schematic_canvas::text_size(transform, SCHEMATIC_TEXT_SIZE_MM);
    let pin_text_offset = crate::schematic_canvas::mm(transform, 0.5);
    for pin in &symbol.pins {
        if !symbol_pin_applies(pin, component) || !pin.visible {
            continue;
        }
        let (Some(conn), Some(root)) =
            (component.placement.pin_connection(pin), component.placement.pin_root(pin))
        else {
            continue;
        };
        let pconn = map(conn);
        let proot = map(root);
        painter.line_segment(
            [pconn, proot],
            egui::Stroke::new(
                1.0_f32,
                if selected { selection_color } else { theme::schematic::PIN },
            ),
        );
        painter.circle_filled(pconn, 1.8_f32, theme::schematic::JUNCTION);
        if !pin.number.is_empty() && symbol.pin_numbers_visible {
            let mid =
                egui::pos2((pconn.x + proot.x) / 2.0, (pconn.y + proot.y) / 2.0 - pin_text_offset);
            painter.text(
                mid,
                egui::Align2::CENTER_BOTTOM,
                &pin.number,
                pin_font.clone(),
                theme::schematic::PIN_NUMBER,
            );
        }
        if !pin.name.is_empty() && pin.name != "~" && symbol.pin_names_visible {
            // place name near root, slightly offset toward inside based on pin angle after transform approximation
            let dx = proot.x - pconn.x;
            let dy = proot.y - pconn.y;
            let (align, pos) = if dx.abs() > dy.abs() {
                if dx > 0.0 {
                    (egui::Align2::LEFT_CENTER, egui::pos2(proot.x + pin_text_offset, proot.y))
                } else {
                    (egui::Align2::RIGHT_CENTER, egui::pos2(proot.x - pin_text_offset, proot.y))
                }
            } else if dy > 0.0 {
                (egui::Align2::CENTER_TOP, egui::pos2(proot.x, proot.y + pin_text_offset))
            } else {
                (egui::Align2::CENTER_BOTTOM, egui::pos2(proot.x, proot.y - pin_text_offset))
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
        let align = egui::Align2([
            if placement.justify_left {
                egui::Align::Min
            } else if placement.justify_right {
                egui::Align::Max
            } else {
                egui::Align::Center
            },
            if placement.justify_top {
                egui::Align::Min
            } else if placement.justify_bottom {
                egui::Align::Max
            } else {
                egui::Align::Center
            },
        ]);
        let font = crate::schematic_canvas::text_size(transform, placement.font_size);
        let angle = -placement.rotation.to_radians() as f32;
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
fn draw_schematic(
    ui: &egui::Ui,
    rect: egui::Rect,
    transform: SchematicTransform,
    document: &SchematicDocument,
    grid_visible: bool,
) {
    let painter = ui.painter().with_clip_rect(rect);
    let map = |x: f64, y: f64| {
        let [screen_x, screen_y] = transform.schematic_to_screen(x, y);
        egui::pos2(rect.min.x + screen_x as f32, rect.min.y + screen_y as f32)
    };
    let data = document.data();
    let selection = document.selection();
    let selection_color = Color32::from_rgb(255, 215, 90);

    painter.rect_filled(rect, 0.0, theme::schematic::BACKGROUND);
    crate::schematic_canvas::draw_grid(&painter, rect, &transform, grid_visible);

    let title = document
        .path()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Untitled schematic".to_string());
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
            sheet_path: "/",
            sheet: "1",
            sheet_count: "1",
            ..crate::schematic_canvas::WorksheetInfo::default()
        },
    );

    let sheet_stroke = egui::Stroke::new(1.0_f32, theme::schematic::SHEET);
    let sheet_font = crate::schematic_canvas::text_size(&transform, SCHEMATIC_TEXT_SIZE_MM);
    let sheet_margin = crate::schematic_canvas::mm(&transform, 0.635);
    for sheet in data.sheets.iter().filter(|sheet| sheet.parent.is_some()) {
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
        let selected = selection == Some(SchematicSelection::Component(component.id));
        let symbol = resolve_schematic_symbol(data, component);
        if let Some(symbol) = symbol {
            draw_symbol_component(
                &painter,
                rect.min,
                &transform,
                component,
                symbol,
                selected,
                selection_color,
            );
        } else {
            let position = component.placement.position;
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

    if let Some(root) = document.root_sheet() {
        let wire_stroke = egui::Stroke::new(1.5_f32, theme::schematic::WIRE);
        for wire in &root.wires {
            let selected = selection == Some(SchematicSelection::Wire(wire.id));
            let stroke =
                if selected { egui::Stroke::new(3.0_f32, selection_color) } else { wire_stroke };
            for segment in wire.points.windows(2) {
                painter.line_segment(
                    [map(segment[0].x, segment[0].y), map(segment[1].x, segment[1].y)],
                    stroke,
                );
            }
            if selected {
                for point in &wire.points {
                    painter.circle_filled(map(point.x, point.y), 3.0, selection_color);
                }
            }
        }
        for junction in &root.junctions {
            let selected = selection == Some(SchematicSelection::Junction(junction.id));
            let center = map(junction.position.x, junction.position.y);
            if selected {
                painter.circle_stroke(center, 7.0, egui::Stroke::new(1.5_f32, selection_color));
            }
            painter.circle_filled(center, 3.5, theme::schematic::JUNCTION);
        }
        for no_connect in &root.no_connects {
            let center = map(no_connect.position.x, no_connect.position.y);
            let selected = selection == Some(SchematicSelection::NoConnect(no_connect.id));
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
        for label in &root.labels {
            let color = match label.label_type {
                LabelType::Local => theme::schematic::LABEL_LOCAL,
                LabelType::Global | LabelType::Power => theme::schematic::LABEL_GLOBAL,
                LabelType::Hierarchical => theme::schematic::LABEL_HIERARCHICAL,
            };
            let center = map(label.position.x, label.position.y);
            if selection == Some(SchematicSelection::Label(label.id)) {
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

fn configure_style(ctx: &egui::Context) {
    theme::install(ctx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::save_design;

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
        assert_eq!(app.mode, StudioMode::Schematic);
        assert_eq!(app.schematic_notice.kind, NoticeKind::Error);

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
        // PCB path is rejected in schematic-only mode.
        assert!(app.launcher_visible);
        assert!(!app.editor_started);
        assert_eq!(app.schematic_notice.kind, NoticeKind::Error);
        assert_eq!(app.recent_documents.entries().len(), 0);

        // A valid schematic path should open and be remembered.
        let sch_path = directory.join("demo.kicad_sch");
        let mut demo = SchematicDocument::demo();
        demo.save_path(&sch_path).expect("demo schematic saves");
        app.open_schematic(sch_path.clone());
        assert_eq!(app.recent_documents.entries().len(), 1);
        assert_eq!(app.recent_documents.entries()[0].path, sch_path);

        // Failed schematic open should not add a recent entry.
        app.open_schematic(directory.join("missing.kicad_sch"));
        assert_eq!(app.schematic_notice.kind, NoticeKind::Error);
        assert_eq!(app.recent_documents.entries().len(), 1);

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
        assert!(app.launcher_visible);
        assert_eq!(app.schematic_notice.kind, NoticeKind::Error);
        assert!(app.schematic_notice.text.contains("schematic-only"));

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
        assert_eq!(app.schematic_value_input, "10k");
        assert_eq!(app.schematic_footprint_input, "");
        app.schematic_value_input = "22k".to_string();
        app.schematic_footprint_input = "Resistor_SMD:R_0805_2012Metric".to_string();
        app.apply_schematic_fields();
        assert_eq!(app.schematic_notice.kind, NoticeKind::Info);
        let component = app
            .schematic
            .as_ref()
            .and_then(SchematicDocument::selected_component)
            .expect("selected component");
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
        assert_eq!(app.schematic_value_input, "10k");
        assert_eq!(app.schematic_footprint_input, "");
        app.redo_schematic();
        app.sync_schematic_property_editor();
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

        let selection = state.select_at(Point::new(28.0, 15.0), 0.5).expect("footprint selected");
        assert!(matches!(selection, BoardSelection::Footprint(1)));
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
            app.right_panel(context);
            app.status_bar(context);
            app.central_panel(context);
        });
        assert!(!output.shapes.is_empty(), "schematic shell did not paint");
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
                graphics: vec![core::symbol::SymbolGraphic::Rectangle {
                    start: Point::new(-1.0, -2.0),
                    end: Point::new(1.0, 2.0),
                    style: Default::default(),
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
                        draw_schematic(ui, rect, transform, &document, false);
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
}
