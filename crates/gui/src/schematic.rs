//! Headless schematic document, canvas transform and wire-capture state.
//!
//! The document owns [`core::project::SchematicData`] and a bounded snapshot
//! history. It does not depend on egui: viewport coordinates are converted by
//! [`SchematicTransform`], and the Studio adapter draws the result. Editing
//! supports component/wire selection, component Value/Footprint fields,
//! continuous preview-based wire chains and undoable object placement/deletion.
//! Symbol graphics, pin geometry, component annotation/deletion and
//! connectivity-derived nets are later increments.

use std::fmt;
use std::path::{Path, PathBuf};

use core::Point;
use core::component::{Component, ComponentPlacement, ComponentProperty};
use core::project::SchematicData;
use core::sheet::{Junction, Label, LabelPosition, LabelType, NoConnect, Sheet, Wire};
use renderer::BoardView;
use uuid::Uuid;

use crate::document::DocumentError;

/// Smallest 2D schematic zoom multiplier.
pub const MIN_SCHEMATIC_ZOOM: f64 = 0.25;
/// Largest 2D schematic zoom multiplier.
pub const MAX_SCHEMATIC_ZOOM: f64 = 32.0;
/// Multiplier applied by one schematic zoom step.
pub const SCHEMATIC_ZOOM_STEP: f64 = 1.25;
/// Wire endpoint snap grid in schematic millimetres.
pub const WIRE_GRID: f64 = 1.27;
/// Maximum number of schematic snapshots retained for undo.
pub const MAX_SCHEMATIC_HISTORY: usize = 64;
/// Maximum number of characters accepted in a placed net label name.
pub const LABEL_NAME_MAX_LEN: usize = 128;
/// Placeholder component body width in schematic millimetres.
pub(crate) const COMPONENT_WIDTH: f64 = 6.35;
/// Placeholder component body height in schematic millimetres.
pub(crate) const COMPONENT_HEIGHT: f64 = 5.08;

/// Active pointer tool in the schematic canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchematicTool {
    /// Select existing objects without inserting geometry.
    Select,
    /// Preview a connected wire chain and finish it as one undoable edit.
    Wire,
    /// Place a junction on the grid.
    Junction,
    /// Place a no-connect marker on the grid.
    NoConnect,
    /// Place a local net label on the grid.
    LocalLabel,
    /// Place a global net label on the grid.
    GlobalLabel,
}

/// Selected root-sheet object, identified independently of list positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchematicSelection {
    /// A placed component.
    Component(Uuid),
    /// A wire on the active root sheet.
    Wire(Uuid),
    /// A junction on the active root sheet.
    Junction(Uuid),
    /// A no-connect marker on the active root sheet.
    NoConnect(Uuid),
    /// A net label on the active root sheet.
    Label(Uuid),
}

/// What a schematic click did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireClick {
    /// The first click set a wire start point.
    Started,
    /// A later click fixed another vertex without committing document history.
    Continued,
    /// The legacy two-click operation committed the pending wire immediately.
    Added,
}

/// Result of KiCad-style no-connect placement at a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoConnectClick {
    /// A new marker was committed.
    Placed(Uuid),
    /// The marker already at that point was removed.
    Removed(Uuid),
}

/// Why a wire-capture click could not change the schematic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchematicEditError {
    /// The schematic has no root sheet.
    NoRootSheet,
    /// The point is not finite.
    InvalidPoint,
    /// A finish/legacy-commit operation arrived before a start point was set.
    NotStarted,
    /// Consecutive resolved wire points are identical.
    SamePoint,
    /// A selection-based action had no selection.
    NoSelection,
    /// The selected component no longer exists.
    MissingComponent,
    /// A selected component does not have exactly one of each requested field.
    MissingComponentField,
    /// Component deletion is deferred until annotation instance ownership exists.
    ComponentDeletionUnsupported,
    /// The selected wire is not on the root sheet.
    MissingWire,
    /// The selected junction is not on the root sheet.
    MissingJunction,
    /// The selected no-connect marker is not on the root sheet.
    MissingNoConnect,
    /// The selected label is not on the root sheet.
    MissingLabel,
    /// A label name was empty after trimming, or longer than
    /// `LABEL_NAME_MAX_LEN` characters.
    InvalidLabelName,
    /// The requested label type has no toolbar placement tool (hierarchical or power).
    UnsupportedLabelType,
}

impl fmt::Display for SchematicEditError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRootSheet => write!(formatter, "the schematic has no root sheet"),
            Self::InvalidPoint => write!(formatter, "the schematic point is not finite"),
            Self::NotStarted => write!(formatter, "click a wire start point first"),
            Self::SamePoint => write!(formatter, "consecutive wire points are the same"),
            Self::NoSelection => write!(formatter, "select a schematic object first"),
            Self::MissingComponent => write!(formatter, "the selected component no longer exists"),
            Self::MissingComponentField => write!(
                formatter,
                "Value/Footprint editing requires exactly one existing field of that name"
            ),
            Self::ComponentDeletionUnsupported => write!(
                formatter,
                "component deletion is deferred until reference instance records are editable"
            ),
            Self::MissingWire => write!(formatter, "the selected wire is not on the root sheet"),
            Self::MissingJunction => {
                write!(formatter, "the selected junction is not on the root sheet")
            }
            Self::MissingNoConnect => {
                write!(formatter, "the selected no-connect is not on the root sheet")
            }
            Self::MissingLabel => write!(formatter, "the selected label is not on the root sheet"),
            Self::InvalidLabelName => write!(
                formatter,
                "the label name must be nonempty and at most {LABEL_NAME_MAX_LEN} characters"
            ),
            Self::UnsupportedLabelType => {
                write!(formatter, "only local and global labels can be placed from the toolbar")
            }
        }
    }
}

impl std::error::Error for SchematicEditError {}

/// Mapping between schematic millimetres and logical viewport points.
///
/// Screen coordinates have their origin at the top-left of the canvas;
/// schematic Y increases upward.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SchematicTransform {
    center_x: f64,
    center_y: f64,
    scale: f64,
    width: f64,
    height: f64,
}

impl SchematicTransform {
    /// Fit the schematic content into a `width` by `height` viewport.
    pub fn for_data(data: &SchematicData, width: f64, height: f64) -> Option<Self> {
        Self::for_view(data, width, height, BoardView::default())
    }

    /// Fit the schematic content and apply a zoom and pan view.
    pub fn for_view(
        data: &SchematicData,
        width: f64,
        height: f64,
        view: BoardView,
    ) -> Option<Self> {
        if !width.is_finite()
            || !height.is_finite()
            || width <= 0.0
            || height <= 0.0
            || !view.zoom.is_finite()
            || view.zoom <= 0.0
        {
            return None;
        }
        let bounds = content_bounds(data).unwrap_or([-25.0, -25.0, 25.0, 25.0]);
        let center =
            view.center.unwrap_or([(bounds[0] + bounds[2]) / 2.0, (bounds[1] + bounds[3]) / 2.0]);
        if center.iter().any(|value| !value.is_finite()) {
            return None;
        }

        let margin = (width.min(height) * 0.08).max(12.0);
        let usable_width = (width - margin * 2.0).max(1.0);
        let usable_height = (height - margin * 2.0).max(1.0);
        let content_width = (bounds[2] - bounds[0]).max(1e-9);
        let content_height = (bounds[3] - bounds[1]).max(1e-9);
        let fit_scale = (usable_width / content_width).min(usable_height / content_height);
        let scale = fit_scale * view.zoom;
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }

        Some(Self { center_x: center[0], center_y: center[1], scale, width, height })
    }

    /// Screen points per schematic millimetre.
    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// Convert schematic millimetres to viewport points.
    pub fn schematic_to_screen(&self, x: f64, y: f64) -> [f64; 2] {
        [
            self.width / 2.0 + (x - self.center_x) * self.scale,
            self.height / 2.0 - (y - self.center_y) * self.scale,
        ]
    }

    /// Convert viewport points to schematic millimetres.
    pub fn screen_to_schematic(&self, x: f64, y: f64) -> [f64; 2] {
        [
            self.center_x + (x - self.width / 2.0) / self.scale,
            self.center_y - (y - self.height / 2.0) / self.scale,
        ]
    }
}

/// A loaded schematic, selection, active tool and bounded edit history.
#[derive(Debug)]
pub struct SchematicDocument {
    data: SchematicData,
    path: Option<PathBuf>,
    view: BoardView,
    tool: SchematicTool,
    selection: Option<SchematicSelection>,
    pending_points: Vec<Point>,
    undo_stack: Vec<SchematicData>,
    redo_stack: Vec<SchematicData>,
    dirty: bool,
    warnings: Vec<String>,
}

impl SchematicDocument {
    /// Create an empty schematic with one root sheet.
    pub fn empty() -> Self {
        let id = Uuid::new_v5(&Uuid::NAMESPACE_OID, b"kaicad-empty-schematic");
        let root = Sheet { id, name: "Root".to_string(), ..Sheet::default() };
        Self::from_data(SchematicData { sheets: vec![root], ..SchematicData::default() })
    }

    /// Build the built-in schematic available from the launcher.
    ///
    /// It exercises every construct the first canvas renders: wires, a
    /// junction, local/global labels, a no-connect, a component placeholder and
    /// a child-sheet symbol.
    pub fn demo() -> Self {
        let root_id = Uuid::from_u128(0x00CA_1CAD_5C01);
        let child_id = Uuid::from_u128(0x00CA_1CAD_5C02);
        let component_id = Uuid::from_u128(0x00CA_1CAD_5C03);
        let mut root = Sheet { id: root_id, name: "Root".to_string(), ..Sheet::default() };
        root.wires = vec![
            Wire {
                id: Uuid::from_u128(0x00CA_1CAD_5C11),
                points: vec![Point::new(30.0, 50.0), Point::new(40.0, 50.0)],
                preserved: Vec::new(),
            },
            Wire {
                id: Uuid::from_u128(0x00CA_1CAD_5C12),
                points: vec![Point::new(40.0, 50.0), Point::new(40.0, 40.0)],
                preserved: Vec::new(),
            },
            Wire {
                id: Uuid::from_u128(0x00CA_1CAD_5C13),
                points: vec![Point::new(40.0, 50.0), Point::new(52.0, 50.0)],
                preserved: Vec::new(),
            },
            Wire {
                id: Uuid::from_u128(0x00CA_1CAD_5C14),
                points: vec![Point::new(62.0, 50.0), Point::new(70.0, 50.0)],
                preserved: Vec::new(),
            },
        ];
        root.junctions = vec![Junction {
            id: Uuid::from_u128(0x00CA_1CAD_5C21),
            position: Point::new(40.0, 50.0),
            preserved: Vec::new(),
        }];
        root.no_connects = vec![NoConnect {
            id: Uuid::from_u128(0x00CA_1CAD_5C22),
            position: Point::new(70.0, 50.0),
            preserved: Vec::new(),
        }];
        root.labels = vec![
            Label {
                id: Uuid::from_u128(0x00CA_1CAD_5C31),
                name: "IN".to_string(),
                label_type: LabelType::Local,
                position: LabelPosition { x: 30.0, y: 50.0, rotation: 0.0 },
                preserved: Vec::new(),
            },
            Label {
                id: Uuid::from_u128(0x00CA_1CAD_5C32),
                name: "GND".to_string(),
                label_type: LabelType::Global,
                position: LabelPosition { x: 40.0, y: 40.0, rotation: 0.0 },
                preserved: Vec::new(),
            },
        ];
        root.components.push(component_id);
        root.children.push(child_id);

        let component = Component {
            id: component_id,
            reference_designator: "R1".to_string(),
            symbol_id: Uuid::new_v5(&Uuid::NAMESPACE_OID, b"Device:R"),
            footprint_id: Uuid::nil(),
            properties: vec![
                ComponentProperty { name: "Reference".to_string(), value: "R1".to_string() },
                ComponentProperty { name: "Value".to_string(), value: "10k".to_string() },
                ComponentProperty { name: "Footprint".to_string(), value: String::new() },
            ],
            // The demo has no imported property nodes to preserve.
            property_placements: Vec::new(),
            placement: ComponentPlacement {
                position: Point::new(57.0, 50.0),
                ..Default::default()
            },
            library_id: "Device:R".to_string(),
            preserved: Vec::new(),
        };
        let child = Sheet {
            id: child_id,
            name: "Power".to_string(),
            parent: Some(root_id),
            file_name: "power.kicad_sch".to_string(),
            position: Point::new(90.0, 25.0),
            size: Point::new(25.0, 20.0),
            ..Sheet::default()
        };

        Self::from_data(SchematicData {
            sheets: vec![root, child],
            components: vec![component],
            ..SchematicData::default()
        })
    }

    /// Wrap existing schematic data, discarding any previous path and history.
    pub fn from_data(data: SchematicData) -> Self {
        Self {
            data,
            path: None,
            view: BoardView::default(),
            tool: SchematicTool::Select,
            selection: None,
            pending_points: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            dirty: false,
            warnings: Vec::new(),
        }
    }

    /// Open a `.kicad_sch` file. On failure the previous document is unchanged.
    pub fn open_path(&mut self, path: impl AsRef<Path>) -> Result<(), DocumentError> {
        let path = path.as_ref();
        match crate::document::load_schematic(path) {
            Ok(loaded) => {
                self.data = loaded.data;
                self.path = Some(path.to_path_buf());
                self.warnings = loaded.warnings;
                self.reset_state();
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    /// Save the schematic to `path`, creating parent directories.
    pub fn save_path(&mut self, path: impl AsRef<Path>) -> Result<(), DocumentError> {
        let path = path.as_ref();
        crate::document::save_schematic(&self.data, path)?;
        self.path = Some(path.to_path_buf());
        self.dirty = false;
        Ok(())
    }

    /// The current schematic data.
    pub fn data(&self) -> &SchematicData {
        &self.data
    }

    /// File path when opened or previously saved.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Current 2D zoom and pan.
    pub fn view(&self) -> BoardView {
        self.view.clone()
    }

    /// Whether the schematic has unsaved wire edits.
    pub fn dirty(&self) -> bool {
        self.dirty
    }

    /// Import warnings retained from the last open.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Last fixed point of the pending wire, if drawing has started.
    pub fn pending_start(&self) -> Option<Point> {
        self.pending_points.last().copied()
    }

    /// Fixed vertices of the uncommitted wire chain, in drawing order.
    ///
    /// These points are preview state only: they do not dirty the document,
    /// create wires or add undo history until [`finish_wire`](Self::finish_wire).
    pub fn pending_points(&self) -> &[Point] {
        &self.pending_points
    }

    /// Whether an edit can be undone.
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Whether an edit can be redone.
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Number of snapshots available for undo.
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    /// The root sheet, if there is one.
    pub fn root_sheet(&self) -> Option<&Sheet> {
        self.root_sheet_index().map(|index| &self.data.sheets[index])
    }

    /// Zoom by `factor` around the current centre.
    pub fn zoom_by(&mut self, factor: f64) -> bool {
        let Some(zoom) = clamped_zoom(self.view.zoom, factor) else {
            return false;
        };
        self.view.zoom = zoom;
        true
    }

    /// Zoom by `factor` around a viewport point, keeping the anchor fixed.
    pub fn zoom_at(&mut self, factor: f64, pixel: [f64; 2], size: [f64; 2]) -> bool {
        let Some(zoom) = clamped_zoom(self.view.zoom, factor) else {
            return false;
        };
        let Some(fit) = SchematicTransform::for_data(&self.data, size[0], size[1]) else {
            return false;
        };
        let Some(current) =
            SchematicTransform::for_view(&self.data, size[0], size[1], self.view.clone())
        else {
            return false;
        };
        let [anchor_x, anchor_y] = current.screen_to_schematic(pixel[0], pixel[1]);
        let scale = fit.scale() * zoom;
        let center = [
            anchor_x - (pixel[0] - size[0] / 2.0) / scale,
            anchor_y + (pixel[1] - size[1] / 2.0) / scale,
        ];
        if !scale.is_finite() || scale <= 0.0 || center.iter().any(|value| !value.is_finite()) {
            return false;
        }
        self.view.center = Some(center);
        self.view.zoom = zoom;
        true
    }

    /// Pan the view by a schematic-space delta in millimetres.
    pub fn pan(&mut self, dx: f64, dy: f64) -> bool {
        if !dx.is_finite() || !dy.is_finite() {
            return false;
        }
        let center = self.view.center.unwrap_or_else(|| {
            content_bounds(&self.data)
                .map(|bounds| [(bounds[0] + bounds[2]) / 2.0, (bounds[1] + bounds[3]) / 2.0])
                .unwrap_or([0.0, 0.0])
        });
        let next = [center[0] + dx, center[1] + dy];
        if next.iter().any(|value| !value.is_finite()) {
            return false;
        }
        self.view.center = Some(next);
        true
    }

    /// Restore the fitted view.
    pub fn reset_view(&mut self) {
        self.view = BoardView::default();
    }

    /// Active pointer tool.
    pub fn tool(&self) -> SchematicTool {
        self.tool
    }

    /// Switch tools, cancelling an in-progress wire and clearing selection.
    pub fn set_tool(&mut self, tool: SchematicTool) {
        if self.tool == tool {
            return;
        }
        self.tool = tool;
        self.pending_points.clear();
        self.selection = None;
    }

    /// Selected component or wire, if any.
    pub fn selection(&self) -> Option<SchematicSelection> {
        self.selection
    }

    /// Select a placed component by stable ID without changing document data.
    pub fn select_component(&mut self, id: Uuid) -> bool {
        if !self.data.components.iter().any(|component| component.id == id) {
            return false;
        }
        self.pending_points.clear();
        self.tool = SchematicTool::Select;
        self.selection = Some(SchematicSelection::Component(id));
        true
    }

    /// Clear selection without editing the schematic or switching tools.
    pub fn clear_selection(&mut self) {
        self.selection = None;
    }

    /// Selected placed component, if the selection is still valid.
    pub fn selected_component(&self) -> Option<&Component> {
        let Some(SchematicSelection::Component(id)) = self.selection else {
            return None;
        };
        self.data.components.iter().find(|component| component.id == id)
    }

    /// Select the visible component body or nearest root-sheet wire at a point.
    ///
    /// `tolerance` is in schematic millimetres. Component bodies use the same
    /// placeholder bounds as the current canvas; they take priority over
    /// wires. Invalid input leaves the existing selection untouched. This is
    /// not pin snapping: KiCad graphics remain invisible in this increment.
    pub fn select_at(&mut self, point: Point, tolerance: f64) -> Option<SchematicSelection> {
        if !point.x.is_finite() || !point.y.is_finite() || !tolerance.is_finite() || tolerance < 0.0
        {
            return self.selection;
        }
        let selection = self.hit_test(point, tolerance);
        self.pending_points.clear();
        self.selection = selection;
        selection
    }

    /// Delete the selected root-sheet wire, junction, no-connect or label as
    /// one undoable operation.
    ///
    /// Component deletion deliberately remains unavailable because preserved
    /// KiCad reference-instance records must change along with placed symbols.
    pub fn delete_selected(&mut self) -> Result<SchematicSelection, SchematicEditError> {
        let selection = self.selection.ok_or(SchematicEditError::NoSelection)?;
        if matches!(selection, SchematicSelection::Component(_)) {
            return Err(SchematicEditError::ComponentDeletionUnsupported);
        }
        let root = self.root_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let sheet = &self.data.sheets[root];
        let mut candidate = self.data.clone();
        match selection {
            SchematicSelection::Component(_) => unreachable!("component deletion rejected above"),
            SchematicSelection::Wire(id) => {
                if !sheet.wires.iter().any(|wire| wire.id == id) {
                    return Err(SchematicEditError::MissingWire);
                }
                candidate.sheets[root].wires.retain(|wire| wire.id != id);
            }
            SchematicSelection::Junction(id) => {
                if !sheet.junctions.iter().any(|junction| junction.id == id) {
                    return Err(SchematicEditError::MissingJunction);
                }
                candidate.sheets[root].junctions.retain(|junction| junction.id != id);
            }
            SchematicSelection::NoConnect(id) => {
                if !sheet.no_connects.iter().any(|no_connect| no_connect.id == id) {
                    return Err(SchematicEditError::MissingNoConnect);
                }
                candidate.sheets[root].no_connects.retain(|no_connect| no_connect.id != id);
            }
            SchematicSelection::Label(id) => {
                if !sheet.labels.iter().any(|label| label.id == id) {
                    return Err(SchematicEditError::MissingLabel);
                }
                candidate.sheets[root].labels.retain(|label| label.id != id);
            }
        }
        self.commit_candidate(candidate);
        self.selection = None;
        Ok(selection)
    }

    /// Edit existing Value and/or Footprint fields on the selected component.
    ///
    /// `None` leaves a field unchanged. A single Apply updates both fields in
    /// one undoable operation; a no-op adds no history and preserves redo.
    /// Missing or ambiguous fields fail before changing data. Unlike a
    /// reference edit, changing these text fields does not alter annotation
    /// instance records. Library resolution is intentionally deferred.
    pub fn set_selected_component_fields(
        &mut self,
        value: Option<&str>,
        footprint: Option<&str>,
    ) -> Result<bool, SchematicEditError> {
        let Some(SchematicSelection::Component(id)) = self.selection else {
            return Err(SchematicEditError::NoSelection);
        };
        let index = self
            .data
            .components
            .iter()
            .position(|component| component.id == id)
            .ok_or(SchematicEditError::MissingComponent)?;
        let component = &self.data.components[index];
        for (name, requested) in [("Value", value), ("Footprint", footprint)] {
            if requested.is_some()
                && component.properties.iter().filter(|property| property.name == name).count() != 1
            {
                return Err(SchematicEditError::MissingComponentField);
            }
        }
        let changed =
            [("Value", value), ("Footprint", footprint)].into_iter().any(|(name, requested)| {
                requested.is_some_and(|new_value| {
                    component
                        .properties
                        .iter()
                        .find(|property| property.name == name)
                        .is_some_and(|property| property.value != new_value)
                })
            });
        if !changed {
            return Ok(false);
        }

        let mut candidate = self.data.clone();
        let component = &mut candidate.components[index];
        if let Some(value) = value {
            component
                .properties
                .iter_mut()
                .find(|property| property.name == "Value")
                .expect("validated Value field")
                .value = value.to_string();
        }
        if let Some(footprint) = footprint {
            component
                .properties
                .iter_mut()
                .find(|property| property.name == "Footprint")
                .expect("validated Footprint field")
                .value = footprint.to_string();
        }
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Resolve a wire point, optionally bypassing the grid for this event.
    ///
    /// KiCad's drawing tools use the Shift modifier for the same temporary
    /// override. The resolved point is shared by preview and commit.
    pub fn resolve_wire_point(
        &self,
        point: Point,
        snap_to_grid: bool,
    ) -> Result<Point, SchematicEditError> {
        if !point.x.is_finite() || !point.y.is_finite() {
            return Err(SchematicEditError::InvalidPoint);
        }
        let resolved = if snap_to_grid { snap_point(point, WIRE_GRID) } else { point };
        if !resolved.x.is_finite() || !resolved.y.is_finite() {
            return Err(SchematicEditError::InvalidPoint);
        }
        Ok(resolved)
    }

    /// Snap a wire endpoint to the one grid shared by preview and commit.
    pub fn snap_wire_point(&self, point: Point) -> Result<Point, SchematicEditError> {
        self.resolve_wire_point(point, true)
    }

    /// Start a new grid-snapped wire chain, replacing any pending chain.
    pub fn begin_wire(&mut self, point: Point) -> Result<WireClick, SchematicEditError> {
        self.begin_wire_with_snap(point, true)
    }

    /// Start a new wire chain with an event-specific grid override.
    pub fn begin_wire_with_snap(
        &mut self,
        point: Point,
        snap_to_grid: bool,
    ) -> Result<WireClick, SchematicEditError> {
        if self.root_sheet_index().is_none() {
            return Err(SchematicEditError::NoRootSheet);
        }
        let point = self.resolve_wire_point(point, snap_to_grid)?;
        self.pending_points.clear();
        self.pending_points.push(point);
        self.selection = None;
        self.tool = SchematicTool::Wire;
        Ok(WireClick::Started)
    }

    /// Handle one click in the continuous wire tool.
    ///
    /// The first click starts a chain. Every later click fixes another vertex
    /// without changing document data or history; call [`finish_wire`](Self::finish_wire)
    /// or double-click to commit the complete chain as one undoable operation.
    pub fn wire_click(
        &mut self,
        point: Point,
        snap_to_grid: bool,
    ) -> Result<WireClick, SchematicEditError> {
        if self.pending_points.is_empty() {
            return self.begin_wire_with_snap(point, snap_to_grid);
        }
        let point = self.resolve_wire_point(point, snap_to_grid)?;
        let start = *self.pending_points.last().expect("pending wire has a point");
        if start.x == point.x && start.y == point.y {
            return Err(SchematicEditError::SamePoint);
        }
        self.pending_points.push(point);
        self.selection = None;
        self.tool = SchematicTool::Wire;
        Ok(WireClick::Continued)
    }

    /// Remove the last fixed vertex without committing or cancelling the chain.
    pub fn undo_last_wire_point(&mut self) -> bool {
        if self.pending_points.len() <= 1 {
            return false;
        }
        self.pending_points.pop();
        true
    }

    /// Finish the pending chain and commit all of its segments in one history step.
    ///
    /// Finishing a start-only chain discards that preview and returns zero.
    pub fn finish_wire(&mut self) -> Result<usize, SchematicEditError> {
        if self.pending_points.is_empty() {
            return Err(SchematicEditError::NotStarted);
        }
        if self.pending_points.len() == 1 {
            self.pending_points.clear();
            return Ok(0);
        }
        let points = self.pending_points.clone();
        self.commit_wire_points(&points)
    }

    /// Compatibility helper: append `point` and immediately finish the chain.
    pub fn add_wire(&mut self, point: Point) -> Result<WireClick, SchematicEditError> {
        if self.pending_points.is_empty() {
            return Err(SchematicEditError::NotStarted);
        }
        let point = self.snap_wire_point(point)?;
        let start = *self.pending_points.last().expect("pending wire has a point");
        if start.x == point.x && start.y == point.y {
            return Err(SchematicEditError::SamePoint);
        }
        let mut points = self.pending_points.clone();
        points.push(point);
        self.commit_wire_points(&points)?;
        Ok(WireClick::Added)
    }

    /// Discard every uncommitted point in the pending wire chain.
    pub fn cancel_wire(&mut self) {
        self.pending_points.clear();
    }

    fn commit_wire_points(&mut self, points: &[Point]) -> Result<usize, SchematicEditError> {
        let index = self.root_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let sheet = &mut candidate.sheets[index];
        for segment in points.windows(2) {
            let [start, end] = segment else { unreachable!("a wire segment has two endpoints") };
            if [start.x, start.y, end.x, end.y].iter().any(|value| !value.is_finite()) {
                return Err(SchematicEditError::InvalidPoint);
            }
            if start.x == end.x && start.y == end.y {
                return Err(SchematicEditError::SamePoint);
            }
            let id = Uuid::new_v5(
                &sheet.id,
                format!(
                    "kaicad-schematic-wire|{}|{}|{}|{}|{}",
                    start.x,
                    start.y,
                    end.x,
                    end.y,
                    sheet.wires.len()
                )
                .as_bytes(),
            );
            sheet.wires.push(Wire { id, points: vec![*start, *end], preserved: Vec::new() });
        }
        let segments = points.len().saturating_sub(1);
        self.commit_candidate(candidate);
        Ok(segments)
    }

    /// Place a grid-snapped junction on the root sheet as one undoable edit.
    ///
    /// The returned UUID is derived from the root-sheet id, the object kind,
    /// the snapped position and the current junction count, so repeating the
    /// same placement produces the same id.
    pub fn place_junction(&mut self, point: Point) -> Result<Uuid, SchematicEditError> {
        let index = self.root_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let position = self.snap_wire_point(point)?;
        let mut candidate = self.data.clone();
        let sheet = &mut candidate.sheets[index];
        let id = Uuid::new_v5(
            &sheet.id,
            format!(
                "kaicad-schematic-junction|{}|{}|{}",
                position.x,
                position.y,
                sheet.junctions.len()
            )
            .as_bytes(),
        );
        sheet.junctions.push(Junction { id, position, preserved: Vec::new() });
        self.commit_candidate(candidate);
        self.selection = None;
        self.tool = SchematicTool::Junction;
        Ok(id)
    }

    /// Place a grid-snapped no-connect marker on the root sheet as one
    /// undoable edit.
    ///
    /// The returned UUID is derived from the root-sheet id, the object kind,
    /// the snapped position and the current no-connect count.
    pub fn place_no_connect(&mut self, point: Point) -> Result<Uuid, SchematicEditError> {
        let index = self.root_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let position = self.snap_wire_point(point)?;
        let mut candidate = self.data.clone();
        let sheet = &mut candidate.sheets[index];
        let id = Uuid::new_v5(
            &sheet.id,
            format!(
                "kaicad-schematic-no-connect|{}|{}|{}",
                position.x,
                position.y,
                sheet.no_connects.len()
            )
            .as_bytes(),
        );
        sheet.no_connects.push(NoConnect { id, position, preserved: Vec::new() });
        self.commit_candidate(candidate);
        self.selection = None;
        self.tool = SchematicTool::NoConnect;
        Ok(id)
    }

    /// Toggle a no-connect marker at a grid-snapped point.
    ///
    /// This follows KiCad's single-click placement tool: clicking an empty
    /// point adds a marker, while clicking an existing marker removes it. Both
    /// directions are independent undoable edits.
    pub fn toggle_no_connect(
        &mut self,
        point: Point,
    ) -> Result<NoConnectClick, SchematicEditError> {
        let index = self.root_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let position = self.snap_wire_point(point)?;
        let existing = self.data.sheets[index]
            .no_connects
            .iter()
            .find(|marker| marker.position.x == position.x && marker.position.y == position.y)
            .map(|marker| marker.id);
        if let Some(id) = existing {
            let mut candidate = self.data.clone();
            candidate.sheets[index].no_connects.retain(|marker| marker.id != id);
            self.commit_candidate(candidate);
            self.selection = None;
            self.tool = SchematicTool::NoConnect;
            Ok(NoConnectClick::Removed(id))
        } else {
            self.place_no_connect(point).map(NoConnectClick::Placed)
        }
    }

    /// Place a grid-snapped local or global net label as one undoable edit.
    ///
    /// The name is trimmed and must contain between 1 and
    /// `LABEL_NAME_MAX_LEN` characters. Hierarchical and power labels have
    /// no placement tool and are rejected before any data changes. The
    /// returned UUID is derived from the root-sheet id, the label kind, the
    /// snapped position, the name and the current label count.
    pub fn place_label(
        &mut self,
        point: Point,
        label_type: LabelType,
        name: &str,
    ) -> Result<Uuid, SchematicEditError> {
        let tool = match label_type {
            LabelType::Local => SchematicTool::LocalLabel,
            LabelType::Global => SchematicTool::GlobalLabel,
            LabelType::Hierarchical | LabelType::Power => {
                return Err(SchematicEditError::UnsupportedLabelType);
            }
        };
        let name = name.trim();
        if name.is_empty() || name.chars().count() > LABEL_NAME_MAX_LEN {
            return Err(SchematicEditError::InvalidLabelName);
        }
        let index = self.root_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let position = self.snap_wire_point(point)?;
        let kind = match label_type {
            LabelType::Local => "local",
            LabelType::Global => "global",
            LabelType::Hierarchical | LabelType::Power => unreachable!("validated label type"),
        };
        let mut candidate = self.data.clone();
        let sheet = &mut candidate.sheets[index];
        let id = Uuid::new_v5(
            &sheet.id,
            format!(
                "kaicad-schematic-label|{kind}|{}|{}|{}|{}",
                position.x,
                position.y,
                name,
                sheet.labels.len()
            )
            .as_bytes(),
        );
        sheet.labels.push(Label {
            id,
            name: name.to_string(),
            label_type,
            position: LabelPosition { x: position.x, y: position.y, rotation: 0.0 },
            preserved: Vec::new(),
        });
        self.commit_candidate(candidate);
        self.selection = None;
        self.tool = tool;
        Ok(id)
    }

    /// Restore the schematic before the most recent edit.
    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo_stack.pop() else {
            return false;
        };
        self.pending_points.clear();
        let current = std::mem::replace(&mut self.data, previous);
        self.redo_stack.push(current);
        self.validate_selection();
        self.dirty = true;
        true
    }

    /// Reapply the most recently undone edit.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.pending_points.clear();
        let current = std::mem::replace(&mut self.data, next);
        push_bounded(&mut self.undo_stack, current);
        self.validate_selection();
        self.dirty = true;
        true
    }

    fn hit_test(&self, point: Point, tolerance: f64) -> Option<SchematicSelection> {
        for component in self.data.components.iter().rev() {
            let center = component.placement.position;
            if center.x.is_finite()
                && center.y.is_finite()
                && (point.x - center.x).abs() <= COMPONENT_WIDTH / 2.0
                && (point.y - center.y).abs() <= COMPONENT_HEIGHT / 2.0
            {
                return Some(SchematicSelection::Component(component.id));
            }
        }
        let root = self.root_sheet()?;

        let mut wire_hit: Option<(f64, Uuid)> = None;
        for wire in &root.wires {
            let distance = wire
                .points
                .windows(2)
                .map(|points| point.distance_to_segment(&points[0], &points[1]))
                .fold(f64::INFINITY, f64::min);
            if distance <= tolerance
                && wire_hit.is_none_or(|(best_distance, _)| distance < best_distance)
            {
                wire_hit = Some((distance, wire.id));
            }
        }
        if let Some((_, id)) = wire_hit {
            return Some(SchematicSelection::Wire(id));
        }

        let mut point_hit: Option<(f64, SchematicSelection)> = None;
        for junction in &root.junctions {
            consider_hit(
                &mut point_hit,
                tolerance,
                point.distance_to(&junction.position),
                SchematicSelection::Junction(junction.id),
            );
        }
        for no_connect in &root.no_connects {
            consider_hit(
                &mut point_hit,
                tolerance,
                point.distance_to(&no_connect.position),
                SchematicSelection::NoConnect(no_connect.id),
            );
        }
        for label in &root.labels {
            consider_hit(
                &mut point_hit,
                tolerance,
                point.distance_to(&Point::new(label.position.x, label.position.y)),
                SchematicSelection::Label(label.id),
            );
        }
        point_hit.map(|(_, selection)| selection)
    }

    fn commit_candidate(&mut self, candidate: SchematicData) {
        push_bounded(&mut self.undo_stack, self.data.clone());
        self.redo_stack.clear();
        self.data = candidate;
        self.pending_points.clear();
        self.dirty = true;
    }

    fn validate_selection(&mut self) {
        self.selection = self.selection.filter(|selection| match *selection {
            SchematicSelection::Component(id) => {
                self.data.components.iter().any(|component| component.id == id)
            }
            SchematicSelection::Wire(id) => {
                self.root_sheet().is_some_and(|root| root.wires.iter().any(|wire| wire.id == id))
            }
            SchematicSelection::Junction(id) => self
                .root_sheet()
                .is_some_and(|root| root.junctions.iter().any(|junction| junction.id == id)),
            SchematicSelection::NoConnect(id) => self
                .root_sheet()
                .is_some_and(|root| root.no_connects.iter().any(|no_connect| no_connect.id == id)),
            SchematicSelection::Label(id) => {
                self.root_sheet().is_some_and(|root| root.labels.iter().any(|label| label.id == id))
            }
        });
    }

    fn root_sheet_index(&self) -> Option<usize> {
        self.data
            .sheets
            .iter()
            .position(|sheet| sheet.parent.is_none())
            .or_else(|| (!self.data.sheets.is_empty()).then_some(0))
    }

    fn reset_state(&mut self) {
        self.view = BoardView::default();
        self.tool = SchematicTool::Select;
        self.selection = None;
        self.pending_points.clear();
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.dirty = false;
    }
}

fn clamped_zoom(current: f64, factor: f64) -> Option<f64> {
    if !factor.is_finite() || factor <= 0.0 {
        return None;
    }
    let zoom = (current * factor).clamp(MIN_SCHEMATIC_ZOOM, MAX_SCHEMATIC_ZOOM);
    (zoom != current).then_some(zoom)
}

fn snap_point(point: Point, grid: f64) -> Point {
    Point::new((point.x / grid).round() * grid, (point.y / grid).round() * grid)
}

fn consider_hit(
    best: &mut Option<(f64, SchematicSelection)>,
    tolerance: f64,
    distance: f64,
    selection: SchematicSelection,
) {
    if distance <= tolerance && best.is_none_or(|(best_distance, _)| distance < best_distance) {
        *best = Some((distance, selection));
    }
}

fn push_bounded(stack: &mut Vec<SchematicData>, data: SchematicData) {
    if stack.len() == MAX_SCHEMATIC_HISTORY {
        stack.remove(0);
    }
    stack.push(data);
}

fn content_bounds(data: &SchematicData) -> Option<[f64; 4]> {
    let mut bounds: Option<[f64; 4]> = None;
    let mut include = |x: f64, y: f64| {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        match &mut bounds {
            Some(values) => {
                values[0] = values[0].min(x);
                values[1] = values[1].min(y);
                values[2] = values[2].max(x);
                values[3] = values[3].max(y);
            }
            None => bounds = Some([x, y, x, y]),
        }
    };

    if let Some(sheet) = data.sheets.iter().find(|sheet| sheet.parent.is_none()) {
        for wire in &sheet.wires {
            for point in &wire.points {
                include(point.x, point.y);
            }
        }
        for junction in &sheet.junctions {
            include(junction.position.x, junction.position.y);
        }
        for no_connect in &sheet.no_connects {
            include(no_connect.position.x, no_connect.position.y);
        }
        for label in &sheet.labels {
            include(label.position.x, label.position.y);
        }
    }

    for component in &data.components {
        let position = component.placement.position;
        include(position.x - COMPONENT_WIDTH / 2.0, position.y - COMPONENT_HEIGHT / 2.0);
        include(position.x + COMPONENT_WIDTH / 2.0, position.y + COMPONENT_HEIGHT / 2.0);
    }

    for sheet in data.sheets.iter().filter(|sheet| sheet.parent.is_some()) {
        let width = sheet.size.x.max(10.0);
        let height = sheet.size.y.max(7.5);
        include(sheet.position.x, sheet.position.y);
        include(sheet.position.x + width, sheet.position.y + height);
    }

    bounds
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> SchematicData {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../kicad-parser/tests/fixtures/compat.kicad_sch");
        crate::document::load_schematic(path).expect("fixture loads").data
    }

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("kaicad-gui-schematic-{}-{}", std::process::id(), Uuid::new_v4()))
            .join(name)
    }

    #[test]
    fn demo_document_has_content_and_fits() {
        let document = SchematicDocument::demo();
        let root = document.root_sheet().expect("root");
        assert_eq!(root.wires.len(), 4);
        assert_eq!(root.labels.len(), 2);
        assert_eq!(root.junctions.len(), 1);
        assert_eq!(root.no_connects.len(), 1);
        assert_eq!(document.data().components.len(), 1);
        assert_eq!(document.data().sheets.len(), 2);
        assert!(SchematicTransform::for_data(document.data(), 800.0, 500.0).is_some());
    }

    #[test]
    fn empty_document_has_a_root_sheet() {
        let document = SchematicDocument::empty();
        assert_eq!(document.root_sheet().expect("root").name, "Root");
        assert!(document.root_sheet().expect("root").wires.is_empty());
        assert!(!document.dirty());
    }

    #[test]
    fn wire_capture_adds_undoes_and_redoes_a_wire() {
        let mut document = SchematicDocument::empty();
        assert_eq!(document.begin_wire(Point::new(10.0, 10.0)).expect("start"), WireClick::Started);
        assert_eq!(document.add_wire(Point::new(20.0, 10.0)).expect("add"), WireClick::Added);

        let root = document.root_sheet().expect("root");
        assert_eq!(root.wires.len(), 1);
        assert_eq!(root.wires[0].points.len(), 2);
        assert!(document.dirty());
        assert!(document.can_undo());

        assert!(document.undo());
        assert!(document.root_sheet().expect("root").wires.is_empty());
        assert!(document.can_redo());

        assert!(document.redo());
        assert_eq!(document.root_sheet().expect("root").wires.len(), 1);
    }

    #[test]
    fn wire_endpoints_snap_to_the_grid_and_reject_a_same_point() {
        let mut document = SchematicDocument::empty();
        document.begin_wire(Point::new(10.1, 9.9)).expect("start");
        document.add_wire(Point::new(20.1, 9.9)).expect("add");
        let wire = &document.root_sheet().expect("root").wires[0];
        assert!((wire.points[0].x - 10.16).abs() < 1e-9);
        assert!((wire.points[0].y - 10.16).abs() < 1e-9);
        assert!((wire.points[1].x - 20.32).abs() < 1e-9);

        document.begin_wire(Point::new(5.0, 5.0)).expect("start");
        assert_eq!(document.add_wire(Point::new(5.0, 5.0)), Err(SchematicEditError::SamePoint));
    }

    #[test]
    fn continuous_wire_preview_finishes_as_one_undoable_chain() {
        let mut document = SchematicDocument::empty();
        assert_eq!(document.wire_click(Point::new(10.0, 10.0), true), Ok(WireClick::Started));
        assert_eq!(document.wire_click(Point::new(20.0, 10.0), true), Ok(WireClick::Continued));
        assert_eq!(document.wire_click(Point::new(20.0, 20.0), true), Ok(WireClick::Continued));
        assert_eq!(document.pending_points().len(), 3);
        assert!(document.root_sheet().expect("root").wires.is_empty());
        assert_eq!(document.undo_len(), 0);
        assert!(!document.dirty());

        assert_eq!(document.finish_wire(), Ok(2));
        assert!(document.pending_points().is_empty());
        let wires = &document.root_sheet().expect("root").wires;
        assert_eq!(wires.len(), 2);
        assert_eq!(wires[0].points[1], wires[1].points[0]);
        assert_eq!(document.undo_len(), 1);
        assert!(document.dirty());

        assert!(document.undo());
        assert!(document.root_sheet().expect("root").wires.is_empty());
        assert!(document.redo());
        assert_eq!(document.root_sheet().expect("root").wires.len(), 2);
    }

    #[test]
    fn wire_backspace_and_shift_grid_override_only_affect_pending_geometry() {
        let mut document = SchematicDocument::empty();
        let start = Point::new(1.03, 2.09);
        let middle = Point::new(4.56, 7.89);
        let end = Point::new(8.12, 9.1);
        document.wire_click(start, false).expect("unsnapped start");
        document.wire_click(middle, false).expect("unsnapped middle");
        document.wire_click(end, false).expect("unsnapped end");
        assert_eq!(document.pending_points(), &[start, middle, end]);
        assert!(document.undo_last_wire_point());
        assert_eq!(document.pending_points(), &[start, middle]);
        assert!(!document.dirty());
        assert_eq!(document.root_sheet().expect("root").wires.len(), 0);

        assert_eq!(document.finish_wire(), Ok(1));
        assert_eq!(document.root_sheet().expect("root").wires[0].points, vec![start, middle]);
        document.wire_click(Point::new(1.0, 1.0), true).expect("new start");
        assert!(!document.undo_last_wire_point());
        assert_eq!(document.pending_points().len(), 1);
    }

    #[test]
    fn finishing_or_cancelling_a_start_only_wire_has_no_document_effect() {
        let mut document = SchematicDocument::empty();
        document.wire_click(Point::new(10.0, 10.0), true).expect("start");
        assert_eq!(document.finish_wire(), Ok(0));
        assert_eq!(document.finish_wire(), Err(SchematicEditError::NotStarted));
        document.begin_wire(Point::new(20.0, 20.0)).expect("another start");
        document.cancel_wire();
        assert!(document.pending_points().is_empty());
        assert!(document.root_sheet().expect("root").wires.is_empty());
        assert_eq!(document.undo_len(), 0);
        assert!(!document.dirty());
    }

    #[test]
    fn captured_wire_saves_and_reloads() {
        let path = temp_path("nested/captured.kicad_sch");
        let mut document = SchematicDocument::empty();
        document.wire_click(Point::new(10.0, 10.0), true).expect("start");
        document.wire_click(Point::new(20.0, 10.0), true).expect("end");
        assert_eq!(document.finish_wire(), Ok(1));
        document.save_path(&path).expect("save");
        assert!(!document.dirty());

        let mut reopened = SchematicDocument::empty();
        reopened.open_path(&path).expect("reopen");
        assert_eq!(reopened.root_sheet().expect("root").wires.len(), 1);
        assert_eq!(reopened.data().sheets.len(), 1);
        assert_eq!(reopened.path(), Some(path.as_path()));
        let _ = std::fs::remove_dir_all(path.parent().and_then(Path::parent).expect("temp root"));
    }

    #[test]
    fn failed_open_preserves_the_current_schematic() {
        let mut document = SchematicDocument::demo();
        let wires = document.root_sheet().expect("root").wires.len();
        let path = temp_path("not-a-schematic.kicad_pcb");
        assert!(document.open_path(path).is_err());
        assert_eq!(document.root_sheet().expect("root").wires.len(), wires);
        assert_eq!(document.path(), None);
    }

    #[test]
    fn selection_uses_visible_component_geometry_after_zoom_and_pan() {
        let mut document = SchematicDocument::from_data(fixture());
        assert_eq!(document.tool(), SchematicTool::Select);
        let component = document.data().components[0].clone();
        document.zoom_at(2.0, [250.0, 150.0], [800.0, 500.0]);
        document.pan(3.0, -2.0);
        let transform =
            SchematicTransform::for_view(document.data(), 800.0, 500.0, document.view())
                .expect("transform");
        let screen = transform
            .schematic_to_screen(component.placement.position.x, component.placement.position.y);
        let point = transform.screen_to_schematic(screen[0], screen[1]);
        assert_eq!(
            document.select_at(Point::new(point[0], point[1]), 6.0 / transform.scale()),
            Some(SchematicSelection::Component(component.id))
        );
        assert!(document.select_component(component.id));
        assert_eq!(document.selection(), Some(SchematicSelection::Component(component.id)));
        assert_eq!(document.selected_component().map(|item| item.id), Some(component.id));
        assert!(!document.select_component(Uuid::new_v4()));
        assert_eq!(
            document.select_at(Point::new(f64::NAN, 0.0), 0.0),
            Some(SchematicSelection::Component(component.id))
        );
        assert_eq!(
            document.select_at(
                Point::new(component.placement.position.x + 1000.0, component.placement.position.y),
                0.01,
            ),
            None
        );
    }

    #[test]
    fn selected_wire_deletion_and_fields_share_undo_redo_history() {
        let mut document = SchematicDocument::demo();
        let component_id = document.data().components[0].id;
        let wire = document.root_sheet().expect("root").wires[0].clone();
        let wire_id = wire.id;
        let wire_middle = Point::new(
            (wire.points[0].x + wire.points[1].x) / 2.0,
            (wire.points[0].y + wire.points[1].y) / 2.0,
        );
        assert!(document.select_component(component_id));
        assert!(
            document
                .set_selected_component_fields(Some("22k"), Some("Resistor_SMD:R_0805_2012Metric"))
                .expect("valid fields")
        );
        assert!(
            !document
                .set_selected_component_fields(Some("22k"), Some("Resistor_SMD:R_0805_2012Metric"))
                .expect("no-op")
        );
        assert_eq!(document.undo_len(), 1);
        assert!(document.dirty());

        assert_eq!(document.select_at(wire_middle, 0.01), Some(SchematicSelection::Wire(wire_id)));
        assert_eq!(document.delete_selected(), Ok(SchematicSelection::Wire(wire_id)));
        assert_eq!(document.root_sheet().expect("root").wires.len(), 3);
        assert_eq!(document.selection(), None);
        assert_eq!(document.undo_len(), 2);
        assert_eq!(document.delete_selected(), Err(SchematicEditError::NoSelection));

        document.clear_selection();
        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").wires.len(), 4);
        assert!(document.undo());
        assert_eq!(
            document.data().components[0]
                .properties
                .iter()
                .find(|p| p.name == "Value")
                .map(|p| p.value.as_str()),
            Some("10k")
        );
        assert!(document.redo());
        assert_eq!(
            document.data().components[0]
                .properties
                .iter()
                .find(|p| p.name == "Value")
                .map(|p| p.value.as_str()),
            Some("22k")
        );
        assert!(document.redo());
        assert_eq!(document.root_sheet().expect("root").wires.len(), 3);
        for index in 0..MAX_SCHEMATIC_HISTORY + 4 {
            assert!(document.select_component(component_id));
            assert!(
                document
                    .set_selected_component_fields(Some(&index.to_string()), None)
                    .expect("value")
            );
        }
        assert_eq!(document.undo_len(), MAX_SCHEMATIC_HISTORY);
    }

    #[test]
    fn invalid_component_edits_are_atomic_and_components_are_not_deletable() {
        let mut data = SchematicDocument::demo().data().clone();
        data.components[0]
            .properties
            .push(ComponentProperty { name: "Value".to_string(), value: "duplicate".to_string() });
        data.components[0].properties.retain(|property| property.name != "Footprint");
        let id = data.components[0].id;
        let mut document = SchematicDocument::from_data(data);
        assert!(document.select_component(id));
        assert_eq!(
            document.set_selected_component_fields(Some("22k"), Some("Missing:Footprint")),
            Err(SchematicEditError::MissingComponentField)
        );
        assert!(
            document.data().components[0]
                .properties
                .iter()
                .any(|property| { property.name == "Value" && property.value == "10k" })
        );
        assert!(!document.can_undo());
        assert!(!document.dirty());
        assert_eq!(
            document.delete_selected(),
            Err(SchematicEditError::ComponentDeletionUnsupported)
        );
        assert_eq!(document.selection(), Some(SchematicSelection::Component(id)));
        assert!(!document.can_undo());
    }

    #[test]
    fn wire_preview_uses_the_committed_grid_point() {
        let mut document = SchematicDocument::empty();
        document.begin_wire(Point::new(10.1, 9.9)).expect("start");
        let preview = document.snap_wire_point(Point::new(20.1, 9.9)).expect("preview");
        document.add_wire(Point::new(20.1, 9.9)).expect("add");
        assert_eq!(document.root_sheet().expect("root").wires[0].points[1], preview);
        document.set_tool(SchematicTool::Select);
        assert_eq!(document.tool(), SchematicTool::Select);
        assert_eq!(document.pending_start(), None);
        assert_eq!(
            document.snap_wire_point(Point::new(f64::INFINITY, 0.0)),
            Err(SchematicEditError::InvalidPoint)
        );
    }

    #[test]
    fn imported_root_edits_undo_delete_and_preserve_unmodelled_nodes() {
        let mut document = SchematicDocument::from_data(fixture());
        let original = document.data().clone();
        let original_wire = original.sheets[0].wires[0].clone();
        let middle = Point::new(
            (original_wire.points[0].x + original_wire.points[1].x) / 2.0,
            (original_wire.points[0].y + original_wire.points[1].y) / 2.0,
        );
        document.begin_wire(Point::new(10.0, 10.0)).expect("start");
        document.add_wire(Point::new(20.0, 10.0)).expect("add");
        assert_eq!(document.root_sheet().expect("root").wires.len(), 3);
        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").wires.len(), 2);
        assert_eq!(
            document.select_at(middle, 0.01),
            Some(SchematicSelection::Wire(original_wire.id))
        );
        assert!(document.delete_selected().is_ok());
        assert_eq!(document.root_sheet().expect("root").wires.len(), 1);
        assert_eq!(document.data().symbols.len(), original.symbols.len());

        let id = document.data().components[0].id;
        assert!(document.select_component(id));
        assert!(
            document
                .set_selected_component_fields(Some("22k"), Some("Library:NewFootprint"))
                .expect("fields")
        );
        let path = temp_path("edited.kicad_sch");
        document.save_path(&path).expect("save preserves source constructs");
        let source = std::fs::read_to_string(&path).expect("source");
        assert!(source.contains("(lib_symbols"));
        assert!(source.contains("(text \"KaiCad compatibility fixture\""));
        assert!(source.contains("(sheet_instances"));
        assert!(!source.contains("10k"));
        let reopened = SchematicDocument::from_data(
            crate::document::load_schematic(&path).expect("edited fixture reloads").data,
        );
        assert_eq!(reopened.root_sheet().expect("root").wires.len(), 1);
        let component = &reopened.data().components[0];
        assert_eq!(
            component.properties.iter().filter(|p| p.name == "Value" && p.value == "22k").count(),
            1
        );
        assert!(
            component
                .properties
                .iter()
                .any(|p| p.name == "Footprint" && p.value == "Library:NewFootprint")
        );
        assert_eq!(reopened.data().sheets.len(), original.sheets.len());
        for sheet in &original.sheets {
            assert!(reopened.data().sheets.iter().any(|candidate| {
                candidate.id == sheet.id && candidate.children == sheet.children
            }));
        }
        let _ = std::fs::remove_dir_all(path.parent().expect("temp root"));
    }

    #[test]
    fn transform_round_trips_coordinates_at_zoom() {
        let data = fixture();
        let transform = SchematicTransform::for_view(
            &data,
            800.0,
            500.0,
            BoardView { center: Some([40.0, 50.0]), zoom: 2.0, ..BoardView::default() },
        )
        .expect("transform");
        for (x, y) in [(40.0, 50.0), (20.0, 20.0), (60.0, 50.0)] {
            let [screen_x, screen_y] = transform.schematic_to_screen(x, y);
            let [round_x, round_y] = transform.screen_to_schematic(screen_x, screen_y);
            assert!((round_x - x).abs() < 1e-9);
            assert!((round_y - y).abs() < 1e-9);
        }
        assert_eq!(transform.schematic_to_screen(40.0, 50.0), [400.0, 250.0]);
    }

    #[test]
    fn pointer_zoom_keeps_the_schematic_anchor_fixed() {
        let mut document = SchematicDocument::from_data(fixture());
        let size = [800.0, 500.0];
        let pixel = [180.0, 120.0];
        let fitted = SchematicTransform::for_data(document.data(), size[0], size[1]).expect("fit");
        let [anchor_x, anchor_y] = fitted.screen_to_schematic(pixel[0], pixel[1]);
        assert!(document.zoom_at(2.0, pixel, size));

        let zoomed =
            SchematicTransform::for_view(document.data(), size[0], size[1], document.view())
                .expect("zoomed");
        let [x, y] = zoomed.screen_to_schematic(pixel[0], pixel[1]);
        assert!((x - anchor_x).abs() < 1e-9);
        assert!((y - anchor_y).abs() < 1e-9);
    }

    #[test]
    fn zoom_pan_and_reset_are_bounded() {
        let mut document = SchematicDocument::from_data(fixture());
        assert!(document.zoom_by(1e9));
        assert_eq!(document.view().zoom, MAX_SCHEMATIC_ZOOM);
        assert!(document.zoom_by(1e-9));
        assert_eq!(document.view().zoom, MIN_SCHEMATIC_ZOOM);
        assert!(!document.zoom_by(0.0));

        document.reset_view();
        assert_eq!(document.view(), BoardView::default());
        assert!(document.pan(4.0, -2.0));
        assert!(document.view().center.is_some());
        assert!(!document.pan(f64::NAN, 0.0));
    }

    #[test]
    fn junction_placement_snaps_is_deterministic_and_undoable() {
        let mut document = SchematicDocument::empty();
        let id = document.place_junction(Point::new(10.1, 9.9)).expect("junction");
        let root = document.root_sheet().expect("root");
        assert_eq!(root.junctions.len(), 1);
        assert_eq!(root.junctions[0].id, id);
        assert!((root.junctions[0].position.x - 10.16).abs() < 1e-9);
        assert!((root.junctions[0].position.y - 10.16).abs() < 1e-9);
        assert!(root.wires.is_empty());
        assert!(root.no_connects.is_empty());
        assert!(root.labels.is_empty());
        assert_eq!(document.undo_len(), 1);
        assert!(document.dirty());
        assert_eq!(document.tool(), SchematicTool::Junction);
        assert_eq!(document.selection(), None);

        assert!(document.undo());
        assert!(document.can_redo());
        assert!(document.root_sheet().expect("root").junctions.is_empty());
        let replacement = document.place_junction(Point::new(10.1, 9.9)).expect("junction again");
        assert_eq!(replacement, id);
        assert!(!document.can_redo());
        assert_eq!(document.undo_len(), 1);
    }

    #[test]
    fn no_connect_placement_snaps_is_deterministic_and_undoable() {
        let mut document = SchematicDocument::empty();
        let id = document.place_no_connect(Point::new(20.1, 19.9)).expect("no-connect");
        let root = document.root_sheet().expect("root");
        assert_eq!(root.no_connects.len(), 1);
        assert_eq!(root.no_connects[0].id, id);
        assert!((root.no_connects[0].position.x - 20.32).abs() < 1e-9);
        assert!((root.no_connects[0].position.y - 20.32).abs() < 1e-9);
        assert!(root.wires.is_empty());
        assert!(root.junctions.is_empty());
        assert!(root.labels.is_empty());
        assert_eq!(document.undo_len(), 1);
        assert!(document.dirty());
        assert_eq!(document.tool(), SchematicTool::NoConnect);
        assert_eq!(document.selection(), None);

        assert!(document.undo());
        assert!(document.can_redo());
        assert!(document.root_sheet().expect("root").no_connects.is_empty());
        let replacement =
            document.place_no_connect(Point::new(20.1, 19.9)).expect("no-connect again");
        assert_eq!(replacement, id);
        assert!(!document.can_redo());
        assert_eq!(document.undo_len(), 1);
    }

    #[test]
    fn no_connect_tool_toggles_an_existing_marker_with_undo_and_redo() {
        let mut document = SchematicDocument::empty();
        let point = Point::new(20.1, 19.9);
        let id = match document.toggle_no_connect(point) {
            Ok(NoConnectClick::Placed(id)) => id,
            other => panic!("expected placement, got {other:?}"),
        };
        assert_eq!(document.root_sheet().expect("root").no_connects.len(), 1);
        assert_eq!(document.undo_len(), 1);

        assert_eq!(document.toggle_no_connect(point), Ok(NoConnectClick::Removed(id)));
        assert!(document.root_sheet().expect("root").no_connects.is_empty());
        assert_eq!(document.undo_len(), 2);
        assert!(document.undo());
        let markers = &document.root_sheet().expect("root").no_connects;
        assert_eq!(markers.len(), 1);
        assert_eq!(markers[0].id, id);
        assert!(document.redo());
        assert!(document.root_sheet().expect("root").no_connects.is_empty());
    }

    #[test]
    fn label_placement_trims_snaps_and_is_deterministic() {
        let mut document = SchematicDocument::empty();
        let id = document
            .place_label(Point::new(20.1, 9.9), LabelType::Local, "  DATA  ")
            .expect("label");
        let root = document.root_sheet().expect("root");
        assert_eq!(root.labels.len(), 1);
        assert_eq!(root.labels[0].id, id);
        assert_eq!(root.labels[0].name, "DATA");
        assert!(matches!(root.labels[0].label_type, LabelType::Local));
        assert!((root.labels[0].position.x - 20.32).abs() < 1e-9);
        assert!((root.labels[0].position.y - 10.16).abs() < 1e-9);
        assert_eq!(root.labels[0].position.rotation, 0.0);
        assert!(root.wires.is_empty());
        assert!(root.junctions.is_empty());
        assert!(root.no_connects.is_empty());
        assert_eq!(document.undo_len(), 1);
        assert!(document.dirty());
        assert_eq!(document.tool(), SchematicTool::LocalLabel);
        assert_eq!(document.selection(), None);

        assert!(document.undo());
        assert!(document.can_redo());
        assert!(document.root_sheet().expect("root").labels.is_empty());
        let replacement = document
            .place_label(Point::new(20.1, 9.9), LabelType::Local, "DATA")
            .expect("label again");
        assert_eq!(replacement, id);
        assert!(!document.can_redo());
        assert_eq!(document.undo_len(), 1);

        document.place_label(Point::new(30.0, 30.0), LabelType::Global, "GND").expect("global");
        let root = document.root_sheet().expect("root");
        assert_eq!(root.labels.len(), 2);
        assert!(matches!(root.labels[1].label_type, LabelType::Global));
        assert_eq!(document.tool(), SchematicTool::GlobalLabel);
    }

    #[test]
    fn invalid_placements_are_atomic_and_bound_label_names() {
        let mut document = SchematicDocument::empty();
        for name in ["", "   ", "\t\n"] {
            assert_eq!(
                document.place_label(Point::new(10.0, 10.0), LabelType::Local, name),
                Err(SchematicEditError::InvalidLabelName)
            );
        }
        let too_long = "x".repeat(LABEL_NAME_MAX_LEN + 1);
        assert_eq!(
            document.place_label(Point::new(10.0, 10.0), LabelType::Global, &too_long),
            Err(SchematicEditError::InvalidLabelName)
        );
        for label_type in [LabelType::Hierarchical, LabelType::Power] {
            assert_eq!(
                document.place_label(Point::new(10.0, 10.0), label_type, "GND"),
                Err(SchematicEditError::UnsupportedLabelType)
            );
        }
        assert_eq!(
            document.place_label(Point::new(f64::NAN, 0.0), LabelType::Local, "A"),
            Err(SchematicEditError::InvalidPoint)
        );
        assert_eq!(
            document.place_junction(Point::new(f64::INFINITY, 0.0)),
            Err(SchematicEditError::InvalidPoint)
        );
        assert_eq!(
            document.place_no_connect(Point::new(0.0, f64::NEG_INFINITY)),
            Err(SchematicEditError::InvalidPoint)
        );

        let root = document.root_sheet().expect("root");
        assert!(root.labels.is_empty());
        assert!(root.junctions.is_empty());
        assert!(root.no_connects.is_empty());
        assert!(root.wires.is_empty());
        assert!(!document.can_undo());
        assert!(!document.dirty());
        assert_eq!(document.tool(), SchematicTool::Select);
        assert_eq!(document.selection(), None);

        let maximum = "x".repeat(LABEL_NAME_MAX_LEN);
        document
            .place_label(Point::new(10.16, 10.16), LabelType::Local, &maximum)
            .expect("maximum length");
        assert_eq!(
            document.root_sheet().expect("root").labels[0].name.chars().count(),
            LABEL_NAME_MAX_LEN
        );
    }

    #[test]
    fn junction_selection_deletion_undo_and_redo() {
        let mut document = SchematicDocument::empty();
        let id = document.place_junction(Point::new(10.16, 10.16)).expect("junction");
        assert_eq!(
            document.select_at(Point::new(10.3, 10.1), 0.5),
            Some(SchematicSelection::Junction(id))
        );

        assert!(document.undo());
        assert_eq!(document.selection(), None);
        assert!(document.redo());
        assert_eq!(document.selection(), None);

        assert_eq!(
            document.select_at(Point::new(10.3, 10.1), 0.5),
            Some(SchematicSelection::Junction(id))
        );
        assert_eq!(document.delete_selected(), Ok(SchematicSelection::Junction(id)));
        assert!(document.root_sheet().expect("root").junctions.is_empty());
        assert_eq!(document.selection(), None);
        assert_eq!(document.undo_len(), 2);

        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").junctions.len(), 1);
        assert!(document.redo());
        assert!(document.root_sheet().expect("root").junctions.is_empty());
    }

    #[test]
    fn no_connect_selection_deletion_undo_and_redo() {
        let mut document = SchematicDocument::empty();
        let id = document.place_no_connect(Point::new(15.24, 15.24)).expect("no-connect");
        assert_eq!(
            document.select_at(Point::new(15.4, 15.1), 0.5),
            Some(SchematicSelection::NoConnect(id))
        );
        assert_eq!(document.delete_selected(), Ok(SchematicSelection::NoConnect(id)));
        assert!(document.root_sheet().expect("root").no_connects.is_empty());
        assert_eq!(document.selection(), None);
        assert_eq!(document.undo_len(), 2);

        assert!(document.undo());
        assert_eq!(
            document.root_sheet().expect("root").no_connects[0].id,
            id,
            "undo restores the no-connect"
        );
        assert!(document.redo());
        assert!(document.root_sheet().expect("root").no_connects.is_empty());
    }

    #[test]
    fn label_selection_deletion_undo_and_redo() {
        let mut document = SchematicDocument::empty();
        let id =
            document.place_label(Point::new(25.4, 25.4), LabelType::Global, "SIG").expect("label");
        assert_eq!(
            document.select_at(Point::new(25.5, 25.3), 0.5),
            Some(SchematicSelection::Label(id))
        );
        assert_eq!(document.delete_selected(), Ok(SchematicSelection::Label(id)));
        assert!(document.root_sheet().expect("root").labels.is_empty());
        assert_eq!(document.selection(), None);
        assert_eq!(document.undo_len(), 2);

        assert!(document.undo());
        let root = document.root_sheet().expect("root");
        assert_eq!(root.labels.len(), 1);
        assert_eq!(root.labels[0].id, id);
        assert_eq!(root.labels[0].name, "SIG");
        assert!(document.redo());
        assert!(document.root_sheet().expect("root").labels.is_empty());
    }

    #[test]
    fn point_selection_prefers_the_nearest_object_and_wires_win() {
        let mut document = SchematicDocument::empty();
        let junction = document.place_junction(Point::new(10.16, 10.16)).expect("junction");
        let no_connect = document.place_no_connect(Point::new(12.7, 10.16)).expect("no-connect");
        let label =
            document.place_label(Point::new(15.24, 10.16), LabelType::Local, "NET").expect("label");

        assert_eq!(
            document.select_at(Point::new(10.3, 10.16), 0.5),
            Some(SchematicSelection::Junction(junction))
        );
        assert_eq!(
            document.select_at(Point::new(12.8, 10.2), 0.5),
            Some(SchematicSelection::NoConnect(no_connect))
        );
        assert_eq!(
            document.select_at(Point::new(15.3, 10.1), 0.5),
            Some(SchematicSelection::Label(label))
        );
        assert_eq!(document.select_at(Point::new(30.48, 30.48), 0.5), None);

        document.begin_wire(Point::new(8.89, 10.16)).expect("start");
        document.add_wire(Point::new(16.51, 10.16)).expect("wire");
        let wire_id = document.root_sheet().expect("root").wires[0].id;
        assert_eq!(
            document.select_at(Point::new(10.16, 10.16), 0.5),
            Some(SchematicSelection::Wire(wire_id)),
            "wires outrank point objects"
        );
    }

    #[test]
    fn placements_preserve_existing_wires_and_components() {
        let mut document = SchematicDocument::demo();
        let original = document.data().clone();
        let original_component = original.components[0].clone();

        document.place_junction(Point::new(1.27, 1.27)).expect("junction");
        document.place_no_connect(Point::new(2.54, 2.54)).expect("no-connect");
        document
            .place_label(Point::new(3.81, 3.81), LabelType::Local, "LOCAL")
            .expect("local label");
        document
            .place_label(Point::new(5.08, 5.08), LabelType::Global, "GLOBAL")
            .expect("global label");

        assert_eq!(document.undo_len(), 4);
        assert_eq!(document.tool(), SchematicTool::GlobalLabel);
        let root = document.root_sheet().expect("root");
        assert_eq!(root.wires.len(), original.sheets[0].wires.len());
        for (current, before) in root.wires.iter().zip(&original.sheets[0].wires) {
            assert_eq!(current.id, before.id);
            assert_eq!(current.points, before.points);
        }
        assert_eq!(root.junctions.len(), original.sheets[0].junctions.len() + 1);
        assert_eq!(root.no_connects.len(), original.sheets[0].no_connects.len() + 1);
        assert_eq!(root.labels.len(), original.sheets[0].labels.len() + 2);
        assert_eq!(root.labels.last().map(|label| label.name.as_str()), Some("GLOBAL"));

        assert_eq!(document.data().components.len(), original.components.len());
        let component = &document.data().components[0];
        assert_eq!(component.id, original_component.id);
        assert_eq!(component.reference_designator, original_component.reference_designator);
        assert_eq!(component.placement.position, original_component.placement.position);
        assert_eq!(component.properties.len(), original_component.properties.len());
        for (current, before) in component.properties.iter().zip(&original_component.properties) {
            assert_eq!(current.name, before.name);
            assert_eq!(current.value, before.value);
        }
    }
}
