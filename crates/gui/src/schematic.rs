//! Headless schematic document, canvas transform and wire-capture state.
//!
//! The document owns [`core::project::SchematicData`] and a bounded snapshot
//! history. It does not depend on egui: viewport coordinates are converted by
//! [`SchematicTransform`], and the Studio adapter draws the result. Editing
//! supports component/wire selection with an object-type selection filter,
//! deterministic label/component search, component transforms and
//! Reference/Value/Footprint fields, continuous preview-based wire chains and
//! undoable object placement/deletion/movement. Pointer-drag preview state and
//! selection hit checks support the Studio canvas adapter. Symbol placement,
//! annotation, connectivity-derived nets and child-sheet loading are later
//! increments.

use std::fmt;
use std::path::{Path, PathBuf};

use core::Point;
use core::component::{Component, ComponentMirror, ComponentPlacement, ComponentProperty};
use core::project::SchematicData;
use core::sheet::{Junction, Label, LabelPosition, LabelType, NoConnect, Sheet, Wire};
use renderer::BoardView;
use uuid::Uuid;

use crate::document::DocumentError;

/// Smallest 2D schematic zoom multiplier supported by KiCad.
pub const MIN_SCHEMATIC_ZOOM: f64 = 0.01;
/// Largest 2D schematic zoom multiplier supported by KiCad.
pub const MAX_SCHEMATIC_ZOOM: f64 = 100.0;
/// Multiplier applied by one schematic zoom step.
pub const SCHEMATIC_ZOOM_STEP: f64 = 1.3;
/// KiCad's default A4 landscape page width in millimetres.
pub const SCHEMATIC_PAGE_WIDTH: f64 = 297.0;
/// KiCad's default A4 landscape page height in millimetres.
pub const SCHEMATIC_PAGE_HEIGHT: f64 = 210.0;
/// Default viewport margin around the complete drawing sheet in logical points.
pub const SCHEMATIC_PAGE_MARGIN: f64 = 12.0;
/// Wire endpoint snap grid in schematic millimetres.
pub const WIRE_GRID: f64 = 1.27;
/// Maximum number of schematic snapshots retained for undo.
pub const MAX_SCHEMATIC_HISTORY: usize = 64;
/// Maximum number of characters accepted in a placed net label name.
pub const LABEL_NAME_MAX_LEN: usize = 128;
/// Maximum number of characters accepted in a component reference designator.
pub const REFERENCE_MAX_LEN: usize = 64;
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

/// Which object types the Select tool can hit on the canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionFilter {
    /// Placed symbols and components.
    pub components: bool,
    /// Root-sheet wires.
    pub wires: bool,
    /// Root-sheet junctions.
    pub junctions: bool,
    /// Root-sheet no-connect markers.
    pub no_connects: bool,
    /// Root-sheet net labels.
    pub labels: bool,
}

impl Default for SelectionFilter {
    fn default() -> Self {
        Self::all()
    }
}

impl SelectionFilter {
    /// Allow every supported object type.
    pub const fn all() -> Self {
        Self { components: true, wires: true, junctions: true, no_connects: true, labels: true }
    }

    /// Whether every object type can be selected.
    pub const fn is_all(&self) -> bool {
        self.components && self.wires && self.junctions && self.no_connects && self.labels
    }

    /// Enable or disable every object type together.
    pub fn set_all(&mut self, enabled: bool) {
        self.components = enabled;
        self.wires = enabled;
        self.junctions = enabled;
        self.no_connects = enabled;
        self.labels = enabled;
    }
}

/// Kind of object returned by the Search bottom pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchematicSearchKind {
    /// A placed component.
    Component,
    /// A root-sheet net label.
    Label,
}

/// One Search-panel result with its stable object ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchematicSearchHit {
    /// Stable component or label ID.
    pub id: Uuid,
    /// Object type that owns `id`.
    pub kind: SchematicSearchKind,
    /// Short display line for the result list.
    pub description: String,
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
    /// Legacy error retained for API compatibility; components are now deletable.
    ComponentDeletionUnsupported,
    /// The selected component placement cannot be rotated or mirrored.
    InvalidComponentPlacement,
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
    /// A reference designator was empty, too long or contained whitespace.
    InvalidReference,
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
            Self::ComponentDeletionUnsupported => write!(
                formatter,
                "component deletion is deferred until reference instance records are editable"
            ),
            Self::InvalidComponentPlacement => {
                write!(formatter, "the component placement cannot be transformed")
            }
            Self::MissingWire => write!(formatter, "the selected wire is not on the root sheet"),
            Self::MissingJunction => {
                write!(formatter, "the selected junction is not on the root sheet")
            }
            Self::MissingNoConnect => {
                write!(formatter, "the selected no-connect is not on the root sheet")
            }
            Self::MissingLabel => write!(formatter, "the selected label is not on the root sheet"),
            Self::MissingComponentField => write!(
                formatter,
                "component field editing requires exactly one existing field of that name"
            ),
            Self::InvalidLabelName => write!(
                formatter,
                "the label name must be nonempty and at most {LABEL_NAME_MAX_LEN} characters"
            ),
            Self::InvalidReference => write!(
                formatter,
                "the reference must be 1 to {REFERENCE_MAX_LEN} characters without whitespace"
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
    /// Fit the complete A4 drawing sheet into a `width` by `height` viewport.
    pub fn for_data(data: &SchematicData, width: f64, height: f64) -> Option<Self> {
        Self::for_view(data, width, height, BoardView::default())
    }

    /// Fit the complete A4 drawing sheet and apply a zoom and pan view.
    pub fn for_view(
        _data: &SchematicData,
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
        let center =
            view.center.unwrap_or([SCHEMATIC_PAGE_WIDTH / 2.0, SCHEMATIC_PAGE_HEIGHT / 2.0]);
        if center.iter().any(|value| !value.is_finite()) {
            return None;
        }

        let margin = SCHEMATIC_PAGE_MARGIN.min(width.min(height) / 4.0);
        let usable_width = (width - margin * 2.0).max(1.0);
        let usable_height = (height - margin * 2.0).max(1.0);
        let fit_scale =
            (usable_width / SCHEMATIC_PAGE_WIDTH).min(usable_height / SCHEMATIC_PAGE_HEIGHT);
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
            self.height / 2.0 + (y - self.center_y) * self.scale,
        ]
    }

    /// Convert viewport points to schematic millimetres.
    pub fn screen_to_schematic(&self, x: f64, y: f64) -> [f64; 2] {
        [
            self.center_x + (x - self.width / 2.0) / self.scale,
            self.center_y + (y - self.height / 2.0) / self.scale,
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
    filter: SelectionFilter,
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
            lib_name: String::new(),
            pins: Vec::new(),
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
            filter: SelectionFilter::default(),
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
            anchor_y - (pixel[1] - size[1] / 2.0) / scale,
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
        let center =
            self.view.center.unwrap_or([SCHEMATIC_PAGE_WIDTH / 2.0, SCHEMATIC_PAGE_HEIGHT / 2.0]);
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

    /// Current Select-tool object filter.
    pub fn selection_filter(&self) -> SelectionFilter {
        self.filter
    }

    /// Replace the Select-tool object filter without changing the document.
    pub fn set_selection_filter(&mut self, filter: SelectionFilter) {
        self.filter = filter;
    }

    /// Select a root-sheet label by stable ID without changing document data.
    pub fn select_label(&mut self, id: Uuid) -> bool {
        if !self.root_sheet().is_some_and(|root| root.labels.iter().any(|label| label.id == id)) {
            return false;
        }
        self.pending_points.clear();
        self.tool = SchematicTool::Select;
        self.selection = Some(SchematicSelection::Label(id));
        true
    }

    /// Find components and root-sheet labels whose names or fields contain `query`.
    ///
    /// Matching is case-insensitive substring matching. An empty query lists
    /// every component and root-sheet label in document order. Child-sheet
    /// file contents are not loaded, so they are not searched.
    pub fn search(&self, query: &str) -> Vec<SchematicSearchHit> {
        let needle = query.trim().to_lowercase();
        let mut hits = Vec::new();
        for component in &self.data.components {
            let value = component
                .properties
                .iter()
                .find(|property| property.name == "Value")
                .map(|property| property.value.as_str())
                .unwrap_or_default();
            let mut searchable =
                format!("{}\n{}\n", component.reference_designator, component.library_id)
                    .to_lowercase();
            for property in &component.properties {
                searchable.push_str(&property.name.to_lowercase());
                searchable.push(' ');
                searchable.push_str(&property.value.to_lowercase());
                searchable.push('\n');
            }
            if needle.is_empty() || searchable.contains(&needle) {
                let description = if value.is_empty() {
                    format!("Symbol {} ({})", component.reference_designator, component.library_id)
                } else {
                    format!(
                        "Symbol {} = {} ({})",
                        component.reference_designator, value, component.library_id
                    )
                };
                hits.push(SchematicSearchHit {
                    id: component.id,
                    kind: SchematicSearchKind::Component,
                    description,
                });
            }
        }
        if let Some(root) = self.root_sheet() {
            for label in &root.labels {
                if needle.is_empty() || label.name.to_lowercase().contains(&needle) {
                    let kind = match label.label_type {
                        LabelType::Local => "local",
                        LabelType::Global => "global",
                        LabelType::Hierarchical => "hierarchical",
                        LabelType::Power => "power",
                    };
                    hits.push(SchematicSearchHit {
                        id: label.id,
                        kind: SchematicSearchKind::Label,
                        description: format!("Label {} ({kind})", label.name),
                    });
                }
            }
        }
        hits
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
    /// `tolerance` is in schematic millimetres. Components with a resolved
    /// symbol use parsed body/pin geometry; unresolved symbols use the
    /// placeholder bounds. Components take priority over wires. Invalid input
    /// leaves the existing selection untouched. This is not pin snapping.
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

    /// Check whether `selection` still exists and its geometry covers `point`.
    ///
    /// `tolerance` is in schematic millimetres. Invalid input returns false.
    /// This read-only check lets a pointer drag start only on the selected
    /// object without changing the selection or document history.
    pub(crate) fn selection_hit_at(
        &self,
        selection: SchematicSelection,
        point: Point,
        tolerance: f64,
    ) -> bool {
        if !point.x.is_finite() || !point.y.is_finite() || !tolerance.is_finite() || tolerance < 0.0
        {
            return false;
        }
        match selection {
            SchematicSelection::Component(id) => {
                self.data.components.iter().find(|component| component.id == id).is_some_and(
                    |component| {
                        component_hit_test(
                            component,
                            resolve_schematic_symbol(&self.data, component),
                            point,
                            tolerance,
                        )
                    },
                )
            }
            SchematicSelection::Wire(id) => self.root_sheet().is_some_and(|root| {
                root.wires.iter().find(|wire| wire.id == id).is_some_and(|wire| {
                    wire.points.windows(2).any(|segment| {
                        point.distance_to_segment(&segment[0], &segment[1]) <= tolerance
                    })
                })
            }),
            SchematicSelection::Junction(id) => self.root_sheet().is_some_and(|root| {
                root.junctions
                    .iter()
                    .find(|junction| junction.id == id)
                    .is_some_and(|junction| point.distance_to(&junction.position) <= tolerance)
            }),
            SchematicSelection::NoConnect(id) => self.root_sheet().is_some_and(|root| {
                root.no_connects
                    .iter()
                    .find(|no_connect| no_connect.id == id)
                    .is_some_and(|no_connect| point.distance_to(&no_connect.position) <= tolerance)
            }),
            SchematicSelection::Label(id) => self.root_sheet().is_some_and(|root| {
                root.labels.iter().find(|label| label.id == id).is_some_and(|label| {
                    point.distance_to(&Point::new(label.position.x, label.position.y)) <= tolerance
                })
            }),
        }
    }

    /// Delete the selected component or root-sheet object as one undoable
    /// operation.
    ///
    /// Deleting a component removes its placed symbol and its preserved
    /// KiCad instance records together; shared `lib_symbols` definitions stay
    /// intact for other instances and for round-trip fidelity.
    pub fn delete_selected(&mut self) -> Result<SchematicSelection, SchematicEditError> {
        let selection = self.selection.ok_or(SchematicEditError::NoSelection)?;
        let root = self.root_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let sheet = &self.data.sheets[root];
        let mut candidate = self.data.clone();
        match selection {
            SchematicSelection::Component(id) => {
                let index = candidate
                    .components
                    .iter()
                    .position(|component| component.id == id)
                    .ok_or(SchematicEditError::MissingComponent)?;
                candidate.components.remove(index);
                for sheet in &mut candidate.sheets {
                    sheet.components.retain(|component| *component != id);
                }
            }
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

    /// Move the selected component or root-sheet object by `delta` millimetres.
    ///
    /// Component property placements move with the component so fields stay
    /// attached. A zero delta adds no history; invalid input fails atomically.
    pub fn move_selected(&mut self, delta: Point) -> Result<bool, SchematicEditError> {
        let selection = self.selection.ok_or(SchematicEditError::NoSelection)?;
        if !delta.x.is_finite() || !delta.y.is_finite() {
            return Err(SchematicEditError::InvalidPoint);
        }
        if delta.x == 0.0 && delta.y == 0.0 {
            return Ok(false);
        }
        let root = self.root_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        match selection {
            SchematicSelection::Component(id) => {
                let index = candidate
                    .components
                    .iter()
                    .position(|component| component.id == id)
                    .ok_or(SchematicEditError::MissingComponent)?;
                let component = &mut candidate.components[index];
                let next = Point::new(
                    component.placement.position.x + delta.x,
                    component.placement.position.y + delta.y,
                );
                if !next.x.is_finite() || !next.y.is_finite() {
                    return Err(SchematicEditError::InvalidPoint);
                }
                if !component.translate_property_placements(delta) {
                    return Err(SchematicEditError::InvalidPoint);
                }
                component.placement.position = next;
            }
            SchematicSelection::Wire(id) => {
                let wire = candidate.sheets[root]
                    .wires
                    .iter_mut()
                    .find(|wire| wire.id == id)
                    .ok_or(SchematicEditError::MissingWire)?;
                if wire.points.iter().any(|point| {
                    !(point.x + delta.x).is_finite() || !(point.y + delta.y).is_finite()
                }) {
                    return Err(SchematicEditError::InvalidPoint);
                }
                for point in &mut wire.points {
                    point.x += delta.x;
                    point.y += delta.y;
                }
            }
            SchematicSelection::Junction(id) => {
                let junction = candidate.sheets[root]
                    .junctions
                    .iter_mut()
                    .find(|junction| junction.id == id)
                    .ok_or(SchematicEditError::MissingJunction)?;
                let next = Point::new(junction.position.x + delta.x, junction.position.y + delta.y);
                if !next.x.is_finite() || !next.y.is_finite() {
                    return Err(SchematicEditError::InvalidPoint);
                }
                junction.position = next;
            }
            SchematicSelection::NoConnect(id) => {
                let no_connect = candidate.sheets[root]
                    .no_connects
                    .iter_mut()
                    .find(|no_connect| no_connect.id == id)
                    .ok_or(SchematicEditError::MissingNoConnect)?;
                let next =
                    Point::new(no_connect.position.x + delta.x, no_connect.position.y + delta.y);
                if !next.x.is_finite() || !next.y.is_finite() {
                    return Err(SchematicEditError::InvalidPoint);
                }
                no_connect.position = next;
            }
            SchematicSelection::Label(id) => {
                let label = candidate.sheets[root]
                    .labels
                    .iter_mut()
                    .find(|label| label.id == id)
                    .ok_or(SchematicEditError::MissingLabel)?;
                let next_x = label.position.x + delta.x;
                let next_y = label.position.y + delta.y;
                if !next_x.is_finite() || !next_y.is_finite() {
                    return Err(SchematicEditError::InvalidPoint);
                }
                label.position.x = next_x;
                label.position.y = next_y;
            }
        }
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Rotate the selected component 90 degrees counter-clockwise.
    pub fn rotate_selected_component_ccw(&mut self) -> Result<bool, SchematicEditError> {
        self.transform_selected_component(Component::rotate_ccw)
    }

    /// Rotate the selected component 90 degrees clockwise.
    pub fn rotate_selected_component_cw(&mut self) -> Result<bool, SchematicEditError> {
        self.transform_selected_component(Component::rotate_cw)
    }

    /// Mirror the selected component across a schematic axis.
    pub fn mirror_selected_component(
        &mut self,
        axis: ComponentMirror,
    ) -> Result<bool, SchematicEditError> {
        self.transform_selected_component(|component| component.mirror_in_place(axis))
    }

    fn transform_selected_component(
        &mut self,
        transform: impl FnOnce(&mut Component) -> bool,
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
        let mut candidate = self.data.clone();
        if !transform(&mut candidate.components[index]) {
            return Err(SchematicEditError::InvalidComponentPlacement);
        }
        self.commit_candidate(candidate);
        Ok(true)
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
        self.set_selected_component_properties(None, value, footprint)
    }

    /// Edit existing Reference, Value and/or Footprint fields in one undoable edit.
    ///
    /// `None` leaves a field unchanged. References are trimmed, must contain
    /// no whitespace and must be at most `REFERENCE_MAX_LEN` characters. The
    /// typed reference and preserved KiCad instance records are updated by the
    /// schematic exporter.
    pub fn set_selected_component_properties(
        &mut self,
        reference: Option<&str>,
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
        let reference = match reference {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty()
                    || trimmed.chars().count() > REFERENCE_MAX_LEN
                    || trimmed.chars().any(char::is_whitespace)
                {
                    return Err(SchematicEditError::InvalidReference);
                }
                Some(trimmed)
            }
            None => None,
        };
        let component = &self.data.components[index];
        for (name, requested) in
            [("Reference", reference), ("Value", value), ("Footprint", footprint)]
        {
            if requested.is_some()
                && component.properties.iter().filter(|property| property.name == name).count() != 1
            {
                return Err(SchematicEditError::MissingComponentField);
            }
        }
        let reference_changed = reference.is_some_and(|new_value| {
            component.reference_designator != new_value
                || component
                    .properties
                    .iter()
                    .find(|property| property.name == "Reference")
                    .is_some_and(|property| property.value != new_value)
        });
        let changed = reference_changed
            || [("Value", value), ("Footprint", footprint)].into_iter().any(|(name, requested)| {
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
        if let Some(reference) = reference {
            component.reference_designator = reference.to_string();
            component
                .properties
                .iter_mut()
                .find(|property| property.name == "Reference")
                .expect("validated Reference field")
                .value = reference.to_string();
        }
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
        if self.filter.components {
            for component in self.data.components.iter().rev() {
                let symbol = resolve_schematic_symbol(&self.data, component);
                if component_hit_test(component, symbol, point, tolerance) {
                    return Some(SchematicSelection::Component(component.id));
                }
            }
        }
        let root = self.root_sheet()?;

        if self.filter.wires {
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
        }

        let mut point_hit: Option<(f64, SchematicSelection)> = None;
        if self.filter.junctions {
            for junction in &root.junctions {
                consider_hit(
                    &mut point_hit,
                    tolerance,
                    point.distance_to(&junction.position),
                    SchematicSelection::Junction(junction.id),
                );
            }
        }
        if self.filter.no_connects {
            for no_connect in &root.no_connects {
                consider_hit(
                    &mut point_hit,
                    tolerance,
                    point.distance_to(&no_connect.position),
                    SchematicSelection::NoConnect(no_connect.id),
                );
            }
        }
        if self.filter.labels {
            for label in &root.labels {
                consider_hit(
                    &mut point_hit,
                    tolerance,
                    point.distance_to(&Point::new(label.position.x, label.position.y)),
                    SchematicSelection::Label(label.id),
                );
            }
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

/// Resolve a placed component to its embedded cached symbol definition.
pub(crate) fn resolve_schematic_symbol<'a>(
    data: &'a SchematicData,
    component: &Component,
) -> Option<&'a core::Symbol> {
    let key = component.cache_lib_id();
    data.symbols.iter().find(|symbol| symbol.name == key || symbol.name == component.library_id)
}

/// Whether a symbol graphic belongs to the component's unit and body style.
pub(crate) fn symbol_graphic_applies(
    style: &core::symbol::SymbolGraphicStyle,
    component: &Component,
) -> bool {
    (style.unit == 0 || component.placement.unit == 0 || style.unit == component.placement.unit)
        && (style.body_style == 0
            || component.placement.body_style == 0
            || style.body_style == component.placement.body_style)
}

/// Whether a symbol pin belongs to the component's unit and body style.
pub(crate) fn symbol_pin_applies(pin: &core::Pin, component: &Component) -> bool {
    (pin.unit == 0 || component.placement.unit == 0 || pin.unit == component.placement.unit)
        && (pin.body_style == 0
            || component.placement.body_style == 0
            || pin.body_style == component.placement.body_style)
}

/// Bounds of the rendered symbol geometry and pins in schematic millimetres.
pub(crate) fn schematic_symbol_bounds(
    component: &Component,
    symbol: &core::Symbol,
) -> Option<[f64; 4]> {
    let mut points = Vec::new();
    let mut saw = false;
    let map = |p: Point| component.placement.transform_library_point(p);
    for graphic in &symbol.graphics {
        if !symbol_graphic_applies(graphic.style(), component) {
            continue;
        }
        saw = true;
        match graphic {
            core::symbol::SymbolGraphic::Rectangle { start, end, .. } => {
                for corner in [*start, *end, Point::new(start.x, end.y), Point::new(end.x, start.y)]
                {
                    if let Some(mapped) = map(corner) {
                        points.push(mapped);
                    }
                }
            }
            core::symbol::SymbolGraphic::Circle { center, radius, .. } => {
                for corner in [
                    Point::new(center.x - *radius, center.y - *radius),
                    Point::new(center.x + *radius, center.y + *radius),
                ] {
                    if let Some(mapped) = map(corner) {
                        points.push(mapped);
                    }
                }
            }
            core::symbol::SymbolGraphic::Polyline { points: line, .. } => {
                for p in line {
                    if let Some(mapped) = map(*p) {
                        points.push(mapped);
                    }
                }
            }
            core::symbol::SymbolGraphic::Arc { start, mid, end, .. } => {
                if let (Some(start), Some(mid), Some(end)) = (map(*start), map(*mid), map(*end)) {
                    points.extend(arc_polyline(start, mid, end));
                }
            }
            core::symbol::SymbolGraphic::Text { position, .. } => {
                if let Some(mapped) = map(*position) {
                    points.push(mapped);
                }
            }
        }
    }
    for pin in &symbol.pins {
        if !symbol_pin_applies(pin, component) {
            continue;
        }
        if let Some(connection) = component.placement.pin_connection(pin) {
            saw = true;
            points.push(connection);
        }
        if let Some(root) = component.placement.pin_root(pin) {
            saw = true;
            points.push(root);
        }
    }
    if !saw || points.is_empty() {
        return None;
    }
    let min_x = points.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
    let min_y = points.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
    let max_x = points.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
    let max_y = points.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
    min_x.is_finite().then_some([min_x, min_y, max_x, max_y])
}

/// Sample the circular arc through `start`, `mid` and `end` in schematic space.
///
/// The points lie on the circle through the three inputs, from `start` to `end`
/// through `mid`. Degenerate or collinear inputs return the three points.
/// Points are spaced by at most 10 degrees, bounded to 2..=72 segments.
pub(crate) fn arc_polyline(start: Point, mid: Point, end: Point) -> Vec<Point> {
    let d =
        2.0 * (start.x * (mid.y - end.y) + mid.x * (end.y - start.y) + end.x * (start.y - mid.y));
    if !d.is_finite() || d.abs() < 1e-9 {
        return vec![start, mid, end];
    }
    let a2 = start.x * start.x + start.y * start.y;
    let b2 = mid.x * mid.x + mid.y * mid.y;
    let c2 = end.x * end.x + end.y * end.y;
    let center = Point::new(
        (a2 * (mid.y - end.y) + b2 * (end.y - start.y) + c2 * (start.y - mid.y)) / d,
        (a2 * (end.x - mid.x) + b2 * (start.x - end.x) + c2 * (mid.x - start.x)) / d,
    );
    let radius = center.distance_to(&start);
    if !radius.is_finite() || radius <= 0.0 {
        return vec![start, mid, end];
    }
    let angle_of = |point: Point| (point.y - center.y).atan2(point.x - center.x);
    let start_angle = angle_of(start);
    let mid_angle = angle_of(mid);
    let end_angle = angle_of(end);
    let tau = std::f64::consts::TAU;
    let forward = (end_angle - start_angle).rem_euclid(tau);
    let mid_offset = (mid_angle - start_angle).rem_euclid(tau);
    let (direction, sweep) =
        if mid_offset <= forward + 1e-9 { (1.0, forward) } else { (-1.0, tau - forward) };
    if sweep <= 1e-9 {
        return vec![start, end];
    }
    let steps = ((sweep / (std::f64::consts::PI / 18.0)).ceil() as usize).clamp(2, 72);
    (0..=steps)
        .map(|index| {
            if index == 0 {
                return start;
            }
            if index == steps {
                return end;
            }
            let angle = start_angle + direction * sweep * (index as f64 / steps as f64);
            Point::new(center.x + radius * angle.cos(), center.y + radius * angle.sin())
        })
        .collect()
}

/// Hit-test one component using its parsed symbol body and pins.
///
/// Components with a resolved symbol use the real geometry; unresolved symbols
/// and symbols with no drawable geometry fall back to the placeholder bounds.
pub(crate) fn component_hit_test(
    component: &Component,
    symbol: Option<&core::Symbol>,
    point: Point,
    tolerance: f64,
) -> bool {
    if let Some(symbol) = symbol {
        if let Some(hit) = symbol_geometry_hit(component, symbol, point, tolerance) {
            return hit;
        }
    }
    placeholder_component_hit(component, point)
}

fn placeholder_component_hit(component: &Component, point: Point) -> bool {
    let center = component.placement.position;
    center.x.is_finite()
        && center.y.is_finite()
        && (point.x - center.x).abs() <= COMPONENT_WIDTH / 2.0
        && (point.y - center.y).abs() <= COMPONENT_HEIGHT / 2.0
}

/// `None` when the symbol has no applicable drawable geometry.
fn symbol_geometry_hit(
    component: &Component,
    symbol: &core::Symbol,
    point: Point,
    tolerance: f64,
) -> Option<bool> {
    let mut saw_geometry = false;
    for graphic in &symbol.graphics {
        if !symbol_graphic_applies(graphic.style(), component) {
            continue;
        }
        match graphic {
            core::symbol::SymbolGraphic::Rectangle { start, end, .. } => {
                saw_geometry = true;
                let (Some(a), Some(b)) = (
                    component.placement.transform_library_point(*start),
                    component.placement.transform_library_point(*end),
                ) else {
                    continue;
                };
                let min_x = a.x.min(b.x) - tolerance;
                let max_x = a.x.max(b.x) + tolerance;
                let min_y = a.y.min(b.y) - tolerance;
                let max_y = a.y.max(b.y) + tolerance;
                if point.x >= min_x && point.x <= max_x && point.y >= min_y && point.y <= max_y {
                    return Some(true);
                }
            }
            core::symbol::SymbolGraphic::Circle { center, radius, .. } => {
                saw_geometry = true;
                if let Some(center) = component.placement.transform_library_point(*center) {
                    if point.distance_to(&center) <= radius.abs() + tolerance {
                        return Some(true);
                    }
                }
            }
            core::symbol::SymbolGraphic::Polyline { points, style } => {
                let mapped: Vec<Point> = points
                    .iter()
                    .filter_map(|p| component.placement.transform_library_point(*p))
                    .collect();
                if mapped.len() < 2 {
                    continue;
                }
                saw_geometry = true;
                if polyline_distance(point, &mapped) <= tolerance {
                    return Some(true);
                }
                let closed = mapped[0].distance_to(&mapped[mapped.len() - 1]) < 1e-6;
                if (closed || style.fill != core::symbol::SymbolFill::None)
                    && point_in_polygon(point, &mapped)
                {
                    return Some(true);
                }
            }
            core::symbol::SymbolGraphic::Arc { start, mid, end, style } => {
                let (Some(start), Some(mid), Some(end)) = (
                    component.placement.transform_library_point(*start),
                    component.placement.transform_library_point(*mid),
                    component.placement.transform_library_point(*end),
                ) else {
                    continue;
                };
                let mapped = arc_polyline(start, mid, end);
                saw_geometry = true;
                if polyline_distance(point, &mapped) <= tolerance {
                    return Some(true);
                }
                if style.fill != core::symbol::SymbolFill::None && point_in_polygon(point, &mapped)
                {
                    return Some(true);
                }
            }
            core::symbol::SymbolGraphic::Text { .. } => {}
        }
    }
    for pin in &symbol.pins {
        if !symbol_pin_applies(pin, component) || !pin.visible {
            continue;
        }
        let (Some(connection), Some(root)) =
            (component.placement.pin_connection(pin), component.placement.pin_root(pin))
        else {
            continue;
        };
        saw_geometry = true;
        if point.distance_to_segment(&connection, &root) <= tolerance
            || point.distance_to(&connection) <= tolerance
        {
            return Some(true);
        }
    }
    saw_geometry.then_some(false)
}

fn polyline_distance(point: Point, points: &[Point]) -> f64 {
    points
        .windows(2)
        .map(|segment| point.distance_to_segment(&segment[0], &segment[1]))
        .fold(f64::INFINITY, f64::min)
}

fn point_in_polygon(point: Point, polygon: &[Point]) -> bool {
    if polygon.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut previous = polygon.len() - 1;
    for index in 0..polygon.len() {
        let a = polygon[index];
        let b = polygon[previous];
        if ((a.y > point.y) != (b.y > point.y))
            && point.x < (b.x - a.x) * (point.y - a.y) / (b.y - a.y) + a.x
        {
            inside = !inside;
        }
        previous = index;
    }
    inside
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
    fn selection_filter_limits_hit_testing_by_object_type() {
        let mut document = SchematicDocument::demo();
        let component_id = document.data().components[0].id;
        assert_eq!(
            document.select_at(Point::new(57.0, 50.0), 3.0),
            Some(SchematicSelection::Component(component_id))
        );
        document
            .set_selection_filter(SelectionFilter { components: false, ..SelectionFilter::all() });
        assert_eq!(document.select_at(Point::new(57.0, 50.0), 3.0), None);

        let label_id = document.root_sheet().expect("root").labels[0].id;
        document.set_selection_filter(SelectionFilter {
            components: false,
            wires: false,
            junctions: false,
            no_connects: false,
            labels: true,
        });
        assert_eq!(
            document.select_at(Point::new(30.0, 50.0), 0.1),
            Some(SchematicSelection::Label(label_id))
        );

        let mut none = SelectionFilter::all();
        none.set_all(false);
        document.set_selection_filter(none);
        assert_eq!(document.select_at(Point::new(30.0, 50.0), 3.0), None);
        assert!(document.select_label(label_id));
        assert_eq!(document.selection(), Some(SchematicSelection::Label(label_id)));
    }

    #[test]
    fn search_lists_symbols_and_labels_and_selects_a_label() {
        let mut document = SchematicDocument::demo();
        assert_eq!(document.search("").len(), 3);
        let gnd = document.search("gnd");
        assert_eq!(gnd.len(), 1);
        assert_eq!(gnd[0].kind, SchematicSearchKind::Label);
        assert!(gnd[0].description.contains("GND"));
        assert!(document.select_label(gnd[0].id));
        assert_eq!(document.selection(), Some(SchematicSelection::Label(gnd[0].id)));
        let value = document.search("10k");
        assert_eq!(value.len(), 1);
        assert_eq!(value[0].kind, SchematicSearchKind::Component);
        assert!(value[0].description.contains("R1"));
        assert!(document.search("no-such-value").is_empty());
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
    fn invalid_component_edits_are_atomic_and_components_are_deletable() {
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
        assert_eq!(document.selection(), Some(SchematicSelection::Component(id)));
        assert_eq!(document.delete_selected(), Ok(SchematicSelection::Component(id)));
        assert!(document.data().components.is_empty());
        assert_eq!(document.selection(), None);
        assert!(document.undo());
        assert_eq!(document.data().components.len(), 1);
        assert_eq!(document.data().components[0].id, id);
        assert!(document.redo());
        assert!(document.data().components.is_empty());
    }

    #[test]
    fn component_move_rotate_mirror_and_delete_round_trip() {
        let mut document = SchematicDocument::from_data(fixture());
        let id = document.data().components[0].id;
        let original = document.data().components[0].clone();
        assert!(document.select_component(id));

        let delta = Point::new(WIRE_GRID, -WIRE_GRID);
        assert!(document.move_selected(delta).expect("move"));
        let moved = &document.data().components[0];
        assert_eq!(
            moved.placement.position,
            Point::new(
                original.placement.position.x + delta.x,
                original.placement.position.y + delta.y
            )
        );
        for (after, before) in moved.property_placements.iter().zip(&original.property_placements) {
            assert_eq!(
                after.position,
                Point::new(before.position.x + delta.x, before.position.y + delta.y),
                "property placements follow a component move"
            );
        }
        assert!(!document.move_selected(Point::new(0.0, 0.0)).expect("no-op"));
        assert_eq!(
            document.move_selected(Point::new(f64::NAN, 0.0)),
            Err(SchematicEditError::InvalidPoint)
        );

        assert!(document.rotate_selected_component_ccw().expect("rotate ccw"));
        assert_eq!(document.data().components[0].placement.rotation, 90.0);
        assert!(document.rotate_selected_component_cw().expect("rotate cw"));
        assert_eq!(document.data().components[0].placement.rotation, 0.0);
        assert!(document.mirror_selected_component(ComponentMirror::Y).expect("mirror"));
        assert_eq!(document.data().components[0].property_placements[0].position.x, {
            let origin = document.data().components[0].placement.position.x;
            origin - (original.property_placements[0].position.x + delta.x - origin)
        });

        let path = temp_path("transformed.kicad_sch");
        document.save_path(&path).expect("save transformed");
        let source = std::fs::read_to_string(&path).expect("read transformed");
        assert!(source.contains("(mirror "), "mirror field is exported");
        let expected_placement = document.data().components[0].placement;
        let expected_properties = document.data().components[0].property_placements.clone();
        let reloaded = crate::document::load_schematic(&path).expect("reload transformed").data;
        let reloaded_component = &reloaded.components[0];
        assert_eq!(reloaded_component.placement.rotation, expected_placement.rotation);
        assert_eq!(reloaded_component.placement.mirror, expected_placement.mirror);
        assert!(
            (reloaded_component.placement.position.x - expected_placement.position.x).abs() < 1e-6
                && (reloaded_component.placement.position.y - expected_placement.position.y).abs()
                    < 1e-6
        );
        assert_eq!(reloaded_component.property_placements.len(), expected_properties.len());
        for (after, before) in
            reloaded_component.property_placements.iter().zip(&expected_properties)
        {
            assert_eq!(after.name, before.name);
            assert_eq!(after.rotation, before.rotation);
            assert_eq!(after.font_size, before.font_size);
            assert_eq!(after.justify_left, before.justify_left);
            assert!(
                (after.position.x - before.position.x).abs() < 1e-6
                    && (after.position.y - before.position.y).abs() < 1e-6,
                "property position survives save/reopen: {after:?} vs {before:?}"
            );
        }

        assert!(document.select_component(id));
        assert_eq!(document.delete_selected(), Ok(SchematicSelection::Component(id)));
        assert!(document.data().components.is_empty());
        let deleted_path = temp_path("deleted.kicad_sch");
        document.save_path(&deleted_path).expect("save deleted");
        let deleted = std::fs::read_to_string(&deleted_path).expect("read deleted");
        assert!(deleted.contains("(lib_symbols"));
        assert!(deleted.contains("(sheet_instances"));
        assert!(!deleted.contains("(lib_id "), "deleted symbol is not written");
        assert!(!deleted.contains("(reference \"R1\")"), "instance record goes with the symbol");
        assert!(document.undo());
        assert_eq!(document.data().components.len(), 1);
        assert!(document.redo());
        assert!(document.data().components.is_empty());
        let _ = std::fs::remove_dir_all(path.parent().expect("temp root"));
        let _ = std::fs::remove_dir_all(deleted_path.parent().expect("temp root"));
    }

    #[test]
    fn reference_editing_updates_property_instances_and_round_trips() {
        let mut document = SchematicDocument::from_data(fixture());
        let id = document.data().components[0].id;
        assert!(document.select_component(id));
        assert!(
            !document.set_selected_component_properties(Some("R1"), None, None).expect("no-op")
        );
        assert_eq!(
            document.set_selected_component_properties(Some("   "), None, None),
            Err(SchematicEditError::InvalidReference)
        );
        assert_eq!(
            document.set_selected_component_properties(Some("R 2"), None, None),
            Err(SchematicEditError::InvalidReference)
        );
        assert_eq!(
            document.set_selected_component_properties(
                Some(&"x".repeat(REFERENCE_MAX_LEN + 1)),
                None,
                None
            ),
            Err(SchematicEditError::InvalidReference)
        );
        assert!(
            document.set_selected_component_properties(Some(" R7 "), None, None).expect("rename")
        );
        let component = &document.data().components[0];
        assert_eq!(component.reference_designator, "R7");
        assert!(
            component
                .properties
                .iter()
                .any(|property| property.name == "Reference" && property.value == "R7")
        );

        let path = temp_path("renamed.kicad_sch");
        document.save_path(&path).expect("save renamed");
        let source = std::fs::read_to_string(&path).expect("read renamed");
        assert!(source.contains("(property \"Reference\" \"R7\""));
        assert!(source.contains("(reference \"R7\")"), "instance reference is updated");
        assert!(!source.contains("(reference \"R1\")"));
        let reloaded = crate::document::load_schematic(&path).expect("reload renamed").data;
        assert_eq!(reloaded.components[0].reference_designator, "R7");
        assert!(document.undo());
        assert_eq!(document.data().components[0].reference_designator, "R1");
        let _ = std::fs::remove_dir_all(path.parent().expect("temp root"));
    }

    #[test]
    fn move_selected_translates_root_sheet_objects() {
        let mut document = SchematicDocument::empty();
        let junction = document.place_junction(Point::new(10.16, 10.16)).expect("junction");
        document.set_tool(SchematicTool::Select);
        assert_eq!(
            document.select_at(Point::new(10.16, 10.16), 0.1),
            Some(SchematicSelection::Junction(junction))
        );
        assert!(document.move_selected(Point::new(1.27, 2.54)).expect("move junction"));
        assert_eq!(
            document.root_sheet().expect("root").junctions[0].position,
            Point::new(11.43, 12.7)
        );
        assert!(document.dirty());

        let label =
            document.place_label(Point::new(20.32, 20.32), LabelType::Local, "NET").expect("label");
        document.set_tool(SchematicTool::Select);
        assert_eq!(
            document.select_at(Point::new(20.32, 20.32), 0.1),
            Some(SchematicSelection::Label(label))
        );
        assert!(document.move_selected(Point::new(-1.27, 0.0)).expect("move label"));
        let moved = &document.root_sheet().expect("root").labels[0];
        assert!((moved.position.x - 19.05).abs() < 1e-9);
        assert!((moved.position.y - 20.32).abs() < 1e-9);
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

    #[test]
    fn component_hit_testing_uses_parsed_symbol_body_and_pins() {
        let root_id = Uuid::new_v5(&Uuid::NAMESPACE_OID, b"hit-test-root");
        let component_id = Uuid::new_v5(&Uuid::NAMESPACE_OID, b"hit-test-component");
        let symbol = core::Symbol {
            name: "Device:R".to_string(),
            graphics: vec![core::symbol::SymbolGraphic::Rectangle {
                start: Point::new(-1.0, -2.0),
                end: Point::new(1.0, 2.0),
                style: Default::default(),
            }],
            pins: vec![core::Pin {
                number: "1".to_string(),
                position: core::symbol::PinPosition { x: -5.08, y: 0.0, angle: 0.0 },
                length: 2.54,
                ..Default::default()
            }],
            ..Default::default()
        };
        let component = Component {
            id: component_id,
            reference_designator: "R1".to_string(),
            symbol_id: Uuid::nil(),
            library_id: "Device:R".to_string(),
            placement: ComponentPlacement {
                position: Point::new(50.0, 50.0),
                unit: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        let unresolved_id = Uuid::new_v5(&Uuid::NAMESPACE_OID, b"hit-test-missing");
        let unresolved = Component {
            id: unresolved_id,
            reference_designator: "U1".to_string(),
            symbol_id: Uuid::nil(),
            library_id: "Missing:Part".to_string(),
            placement: ComponentPlacement {
                position: Point::new(100.0, 50.0),
                unit: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        let data = SchematicData {
            sheets: vec![Sheet { id: root_id, name: "Root".to_string(), ..Sheet::default() }],
            symbols: vec![symbol],
            components: vec![component, unresolved],
            ..SchematicData::default()
        };
        let mut document = SchematicDocument::from_data(data);

        assert_eq!(
            document.select_at(Point::new(50.0, 50.0), 0.05),
            Some(SchematicSelection::Component(component_id)),
            "clicking the rendered body selects the component"
        );
        assert_eq!(
            document.select_at(Point::new(44.92, 50.0), 0.05),
            Some(SchematicSelection::Component(component_id)),
            "clicking the pin connection selects the component"
        );
        assert_eq!(
            document.select_at(Point::new(46.0, 50.0), 0.05),
            Some(SchematicSelection::Component(component_id)),
            "clicking the pin line selects the component"
        );
        assert_eq!(
            document.select_at(Point::new(47.9, 52.3), 0.05),
            None,
            "the old placeholder area outside the symbol and pins is not selectable"
        );
        assert_eq!(
            document.select_at(Point::new(52.5, 50.0), 0.05),
            None,
            "empty space beside the body is not selectable"
        );
        assert_eq!(
            document.select_at(Point::new(102.3, 52.1), 0.05),
            Some(SchematicSelection::Component(unresolved_id)),
            "unresolved symbols keep the placeholder hit box"
        );
        assert_eq!(document.select_at(Point::new(90.0, 90.0), 0.05), None);
    }

    #[test]
    fn symbol_arc_sampling_follows_the_mid_point_and_stays_on_the_circle() {
        let start = Point::new(1.0, 0.0);
        let mid = Point::new(0.0, 1.0);
        let end = Point::new(-1.0, 0.0);
        let points = arc_polyline(start, mid, end);
        assert!(points.len() >= 18);
        assert_eq!(points[0], start);
        assert_eq!(points[points.len() - 1], end);
        for point in &points {
            assert!((point.distance_to(&Point::new(0.0, 0.0)) - 1.0).abs() < 1e-6);
            assert!(point.y >= -1e-9, "the arc must pass through the upper mid point");
        }
        assert!(points.iter().any(|point| point.distance_to(&mid) < 0.05));

        let reversed = arc_polyline(end, mid, start);
        assert_eq!(reversed[0], end);
        assert_eq!(reversed[reversed.len() - 1], start);
        assert!(reversed.iter().all(|point| point.y >= -1e-9));

        let collinear = arc_polyline(start, Point::new(0.0, 0.0), end);
        assert_eq!(collinear, vec![start, Point::new(0.0, 0.0), end]);
    }

    #[test]
    fn symbol_bounds_include_arcs_and_pins() {
        let component = Component {
            library_id: "Device:A".to_string(),
            placement: ComponentPlacement {
                position: Point::new(10.0, 20.0),
                unit: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        let symbol = core::Symbol {
            name: "Device:A".to_string(),
            graphics: vec![core::symbol::SymbolGraphic::Arc {
                start: Point::new(1.0, 0.0),
                mid: Point::new(0.0, 1.0),
                end: Point::new(-1.0, 0.0),
                style: Default::default(),
            }],
            pins: vec![core::Pin {
                position: core::symbol::PinPosition { x: 0.0, y: -5.08, angle: 90.0 },
                length: 2.54,
                ..Default::default()
            }],
            ..Default::default()
        };
        let bounds = schematic_symbol_bounds(&component, &symbol).expect("bounds");
        assert!(bounds[0] <= 9.0 + 1e-9 && bounds[0] >= 8.9, "left arc bound {bounds:?}");
        assert!(bounds[2] >= 11.0 - 1e-9, "right arc bound {bounds:?}");
        assert!(bounds[1] <= 19.0 + 1e-9, "arc top bound {bounds:?}");
        assert!(bounds[3] >= 25.08 - 1e-9, "pin connection extends the bottom bound");
    }

    #[test]
    fn selection_hit_at_checks_only_the_selected_object_geometry() {
        let document = SchematicDocument::demo();
        let component = &document.data().components[0];
        let component_selection = SchematicSelection::Component(component.id);
        assert!(document.selection_hit_at(component_selection, component.placement.position, 0.1));
        assert!(!document.selection_hit_at(component_selection, Point::new(100.0, 150.0), 0.1));
        assert!(!document.selection_hit_at(component_selection, Point::new(f64::NAN, 0.0), 0.1));

        let root = document.root_sheet().expect("root");
        let wire = &root.wires[0];
        let wire_selection = SchematicSelection::Wire(wire.id);
        let midpoint = Point::new(
            (wire.points[0].x + wire.points[1].x) / 2.0,
            (wire.points[0].y + wire.points[1].y) / 2.0,
        );
        assert!(document.selection_hit_at(wire_selection, midpoint, 0.1));
        assert!(!document.selection_hit_at(wire_selection, component.placement.position, 0.1));

        let missing = SchematicSelection::Label(Uuid::nil());
        assert!(!document.selection_hit_at(missing, midpoint, 0.1));
    }
}
