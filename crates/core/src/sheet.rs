//! Schematic sheet definitions for hierarchical designs.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A single schematic sheet in a hierarchical design.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Sheet {
    pub id: Uuid,
    pub name: String,
    /// Explicit page number saved in the sheet instance, when set.
    #[serde(default)]
    pub page_number: Option<u32>,
    /// Per-parent-instance page table from the `(instances ...)` node.
    #[serde(default)]
    pub instance_pages: Vec<SheetInstancePage>,
    pub parent: Option<Uuid>,
    pub children: Vec<Uuid>,
    pub components: Vec<Uuid>,
    pub wires: Vec<Wire>,
    /// Bus lines drawn on this sheet.
    #[serde(default)]
    pub buses: Vec<Bus>,
    /// Bus alias definitions saved in this sheet's source file.
    #[serde(default)]
    pub bus_aliases: Vec<BusAlias>,
    /// Wire-to-bus entry strokes drawn on this sheet.
    #[serde(default)]
    pub bus_entries: Vec<BusEntry>,
    /// Directive labels that assign net and component classes.
    #[serde(default)]
    pub directive_labels: Vec<DirectiveLabel>,
    /// Schematic rule areas that scope directives and component attributes.
    #[serde(default)]
    pub rule_areas: Vec<RuleArea>,
    /// Non-electrical line, shape and text objects drawn on this sheet.
    #[serde(default)]
    pub graphics: Vec<SheetGraphic>,
    pub labels: Vec<Label>,
    /// Source schematic filename for a child sheet; empty for the root sheet.
    #[serde(default)]
    pub file_name: String,
    /// Sheet-symbol placement in schematic millimetres.
    #[serde(default)]
    pub position: crate::geometry::Point,
    /// Sheet-symbol size in schematic millimetres.
    #[serde(default)]
    pub size: crate::geometry::Point,
    /// Hierarchical sheet pins drawn on this sheet symbol's border.
    #[serde(default)]
    pub pins: Vec<SheetPin>,
    /// Electrical junctions on this sheet.
    #[serde(default)]
    pub junctions: Vec<Junction>,
    /// Explicit no-connect markers on this sheet.
    #[serde(default)]
    pub no_connects: Vec<NoConnect>,
    /// Source constructs with no KaiCad model field, retained for export.
    #[serde(default)]
    pub preserved: Vec<crate::PreservedNode>,
    /// Persistent groups of objects drawn on this sheet.
    #[serde(default)]
    pub groups: Vec<SheetGroup>,
    /// Source document for a child sheet file, retained for bundle export.
    #[serde(default)]
    pub source: Option<crate::SourceDocument>,
}

/// One page-number record from a sheet symbol's `(instances ...)` node.
///
/// KiCad keys page numbers by the instance path of the parent sheet, so a
/// sheet symbol inside a reused sheet has one record per parent instance.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SheetInstancePage {
    /// Project name stored in the source node; may be empty.
    #[serde(default)]
    pub project: String,
    /// Parent sheet instance path, for example `/root-uuid`.
    pub path: String,
    /// Explicit page number for this parent instance.
    pub page: u32,
    /// Unmodelled children such as variants, retained for export.
    #[serde(default)]
    pub preserved: Vec<crate::PreservedNode>,
}

impl Sheet {
    /// Explicit page number for one parent instance path.
    pub fn page_for_path(&self, path: &str) -> Option<u32> {
        self.instance_pages
            .iter()
            .find(|entry| entry.path == path)
            .map(|entry| entry.page)
            .or(self.page_number)
    }

    /// Set or clear the page number for one parent instance path.
    ///
    /// Adds a table entry when the sheet already has a page table, or when
    /// `page` is set and the table is empty. Returns `true` when anything
    /// changed.
    pub fn set_page_for_path(&mut self, path: &str, page: Option<u32>) -> bool {
        let before = (self.page_number, self.instance_pages.clone());
        match page {
            Some(page) => {
                self.page_number = Some(page);
                if let Some(entry) = self.instance_pages.iter_mut().find(|entry| entry.path == path)
                {
                    entry.page = page;
                } else if !self.instance_pages.is_empty() {
                    let project = self
                        .instance_pages
                        .first()
                        .map(|entry| entry.project.clone())
                        .unwrap_or_default();
                    self.instance_pages.push(SheetInstancePage {
                        project,
                        path: path.to_string(),
                        page,
                        preserved: Vec::new(),
                    });
                }
            }
            None => {
                self.instance_pages.retain(|entry| entry.path != path);
                self.page_number = None;
            }
        }
        before != (self.page_number, self.instance_pages.clone())
    }
}

fn default_sheet_pin_font_size() -> f64 {
    1.27
}

/// A named persistent group of schematic objects.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SheetGroup {
    /// Stable group UUID.
    pub id: Uuid,
    /// Display name saved in the `(group ...)` record.
    pub name: String,
    /// UUIDs of the member objects on the sheet.
    #[serde(default)]
    pub members: Vec<Uuid>,
}

/// A hierarchical sheet pin drawn on a child-sheet symbol border.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SheetPin {
    /// Stable pin UUID from the source, or a deterministic fallback.
    pub id: Uuid,
    /// Pin label shown inside the sheet border.
    pub name: String,
    /// Electrical type of the pin.
    #[serde(default)]
    pub electrical_type: crate::symbol::PinType,
    /// Connection point on the sheet border in schematic millimetres.
    pub position: crate::geometry::Point,
    /// Pin rotation in degrees: 0 right, 90 top, 180 left, 270 bottom.
    #[serde(default)]
    pub rotation: f64,
    /// Pin label text height in schematic millimetres.
    #[serde(default = "default_sheet_pin_font_size")]
    pub font_size: f64,
    /// Whether the pin label is left-justified at its anchor.
    #[serde(default)]
    pub justify_left: bool,
    /// Whether the pin label is right-justified at its anchor.
    #[serde(default)]
    pub justify_right: bool,
}

impl Default for SheetPin {
    fn default() -> Self {
        Self {
            id: Uuid::nil(),
            name: String::new(),
            electrical_type: crate::symbol::PinType::Unspecified,
            position: crate::geometry::Point::default(),
            rotation: 0.0,
            font_size: default_sheet_pin_font_size(),
            justify_left: false,
            justify_right: false,
        }
    }
}

/// An electrical junction where three or more wires meet.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Junction {
    pub id: Uuid,
    pub position: crate::geometry::Point,
    /// Source diameter, colour and other unmodelled fields.
    #[serde(default)]
    pub preserved: Vec<crate::PreservedNode>,
}

/// An explicit no-connect marker.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NoConnect {
    pub id: Uuid,
    pub position: crate::geometry::Point,
    /// Source unmodelled fields.
    #[serde(default)]
    pub preserved: Vec<crate::PreservedNode>,
}

/// A wire connecting two points on a schematic sheet.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Wire {
    pub id: uuid::Uuid,
    pub points: Vec<WirePoint>,
    /// Source stroke and other unmodelled fields.
    #[serde(default)]
    pub preserved: Vec<crate::PreservedNode>,
}

/// A point on a wire.
pub type WirePoint = crate::geometry::Point;

/// A bus line connecting two or more points on a schematic sheet.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Bus {
    /// Stable bus UUID from the source, or a deterministic fallback.
    pub id: Uuid,
    /// Ordered polyline points.
    pub points: Vec<BusPoint>,
    /// Source stroke and other unmodelled fields.
    #[serde(default)]
    pub preserved: Vec<crate::PreservedNode>,
}

/// A point on a bus.
pub type BusPoint = crate::geometry::Point;

/// A reusable bus alias definition saved in a schematic file.
///
/// The alias name is used inside a group bus label such as `{USB}` or
/// `USB1{USB}`. Members are stored as source text so vector and group
/// members round-trip before expansion.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BusAlias {
    /// Alias name referenced inside group braces.
    pub name: String,
    /// Member names or vector/group bus expressions.
    #[serde(default)]
    pub members: Vec<String>,
    /// Source unmodelled children retained for export.
    #[serde(default)]
    pub preserved: Vec<crate::PreservedNode>,
}

impl BusAlias {
    /// Build an alias from a name and member strings.
    pub fn new(
        name: impl Into<String>,
        members: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            name: name.into(),
            members: members.into_iter().map(Into::into).collect(),
            preserved: Vec::new(),
        }
    }
}

/// A wire-to-bus entry stroke.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BusEntry {
    /// Stable entry UUID from the source, or a deterministic fallback.
    pub id: Uuid,
    /// Entry start point in schematic millimetres.
    pub position: crate::geometry::Point,
    /// Entry offset in schematic millimetres; the end point is `position + size`.
    pub size: crate::geometry::Point,
    /// Source stroke and other unmodelled fields.
    #[serde(default)]
    pub preserved: Vec<crate::PreservedNode>,
}

impl BusEntry {
    /// Entry end point in schematic millimetres.
    pub fn end(&self) -> crate::geometry::Point {
        crate::geometry::Point::new(self.position.x + self.size.x, self.position.y + self.size.y)
    }
}

/// One property of a directive label, such as `Net Class` or `Component Class`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DirectiveField {
    /// Property name as stored in the source file.
    pub name: String,
    /// Property value.
    pub value: String,
    /// Source placement, effects and unknown children retained for export.
    #[serde(default)]
    pub preserved: Vec<crate::PreservedNode>,
}

fn default_directive_length() -> f64 {
    2.54
}

fn default_directive_shape() -> String {
    "round".to_string()
}

fn default_directive_font_size() -> f64 {
    1.27
}

/// A directive label that assigns design classes without naming a net.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirectiveLabel {
    /// Stable directive-label UUID.
    pub id: Uuid,
    /// Label text. KiCad normally stores an empty string here.
    #[serde(default)]
    pub text: String,
    /// Connection point in schematic millimetres.
    #[serde(default)]
    pub position: crate::geometry::Point,
    /// Rotation in degrees.
    #[serde(default)]
    pub rotation: f64,
    /// Flag length in schematic millimetres.
    #[serde(default = "default_directive_length")]
    pub length: f64,
    /// Flag shape token, for example `round` or `rectangle`.
    #[serde(default = "default_directive_shape")]
    pub shape: String,
    /// Label text height in schematic millimetres.
    #[serde(default = "default_directive_font_size")]
    pub font_size: f64,
    /// Directive properties, including `Net Class` and `Component Class`.
    #[serde(default)]
    pub fields: Vec<DirectiveField>,
    /// Source effects and unknown children retained for export.
    #[serde(default)]
    pub preserved: Vec<crate::PreservedNode>,
}

impl Default for DirectiveLabel {
    fn default() -> Self {
        Self {
            id: Uuid::nil(),
            text: String::new(),
            position: crate::geometry::Point::default(),
            rotation: 0.0,
            length: default_directive_length(),
            shape: default_directive_shape(),
            font_size: default_directive_font_size(),
            fields: Vec::new(),
            preserved: Vec::new(),
        }
    }
}

impl DirectiveLabel {
    /// Whether `name` is the canonical net-class directive field.
    pub fn is_net_class_field(name: &str) -> bool {
        matches!(name.trim(), "Net Class" | "Netclass" | "NetClass")
    }

    /// Whether `name` is the canonical component-class directive field.
    pub fn is_component_class_field(name: &str) -> bool {
        matches!(name.trim(), "Component Class" | "ComponentClass")
    }

    /// Value of the net-class field, or an empty string when absent.
    pub fn net_class(&self) -> &str {
        self.fields
            .iter()
            .find(|field| Self::is_net_class_field(&field.name))
            .map(|field| field.value.as_str())
            .unwrap_or("")
    }

    /// Value of the component-class field, or an empty string when absent.
    pub fn component_class(&self) -> &str {
        self.fields
            .iter()
            .find(|field| Self::is_component_class_field(&field.name))
            .map(|field| field.value.as_str())
            .unwrap_or("")
    }

    /// Set the net-class value, replacing all matching fields with one.
    pub fn set_net_class(&mut self, value: &str) {
        set_directive_field(&mut self.fields, "Net Class", Self::is_net_class_field, value);
    }

    /// Set the component-class value, replacing all matching fields with one.
    pub fn set_component_class(&mut self, value: &str) {
        set_directive_field(
            &mut self.fields,
            "Component Class",
            Self::is_component_class_field,
            value,
        );
    }
}

fn set_directive_field(
    fields: &mut Vec<DirectiveField>,
    canonical: &str,
    matches: fn(&str) -> bool,
    value: &str,
) {
    let mut found = false;
    fields.retain_mut(|field| {
        if !matches(&field.name) {
            return true;
        }
        if found {
            return false;
        }
        found = true;
        field.value = value.to_string();
        true
    });
    if !found {
        fields.push(DirectiveField {
            name: canonical.to_string(),
            value: value.to_string(),
            preserved: Vec::new(),
        });
    }
}

fn default_rule_area_stroke_type() -> String {
    "dash".to_string()
}

fn default_true() -> bool {
    true
}

/// A closed schematic rule area with optional symbol attribute overrides.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleArea {
    /// Stable rule-area UUID from the shape in the source file.
    pub id: Uuid,
    /// Closed polygon vertices in schematic millimetres.
    #[serde(default)]
    pub points: Vec<crate::geometry::Point>,
    /// Stroke width in schematic millimetres; zero uses the default.
    #[serde(default)]
    pub width: f64,
    /// Stroke line style token, normally `dash`.
    #[serde(default = "default_rule_area_stroke_type")]
    pub stroke_type: String,
    /// Whether the area is filled.
    #[serde(default)]
    pub fill: bool,
    /// Exclude covered symbols from simulation.
    #[serde(default)]
    pub exclude_from_sim: bool,
    /// Include covered symbols in the bill of materials.
    #[serde(default = "default_true")]
    pub in_bom: bool,
    /// Include covered symbols on the board.
    #[serde(default = "default_true")]
    pub on_board: bool,
    /// Exclude covered symbols from population.
    #[serde(default)]
    pub dnp: bool,
    /// Source children that have no KaiCad field, retained for export.
    #[serde(default)]
    pub preserved: Vec<crate::PreservedNode>,
}

impl Default for RuleArea {
    fn default() -> Self {
        Self {
            id: Uuid::nil(),
            points: Vec::new(),
            width: 0.0,
            stroke_type: default_rule_area_stroke_type(),
            fill: false,
            exclude_from_sim: false,
            in_bom: true,
            on_board: true,
            dnp: false,
            preserved: Vec::new(),
        }
    }
}

impl RuleArea {
    /// Whether this area has no symbol-attribute effect of its own.
    ///
    /// KiCad hides such areas together with their directive labels when
    /// directive-label display is off.
    pub fn is_directive_label_only(&self) -> bool {
        !self.exclude_from_sim && self.in_bom && self.on_board && !self.dnp
    }
}

/// A non-electrical graphic object drawn on a schematic sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SheetGraphic {
    /// An open line or polyline.
    Polyline {
        /// Stable object UUID.
        id: Uuid,
        /// Ordered vertices.
        points: Vec<crate::geometry::Point>,
        /// Stroke width in millimetres; zero means the KiCad default.
        #[serde(default)]
        width: f64,
        /// Whether the outline is filled.
        #[serde(default)]
        fill: bool,
        /// Source unmodelled fields.
        #[serde(default)]
        preserved: Vec<crate::PreservedNode>,
    },
    /// A Bezier curve through its control points.
    Bezier {
        /// Stable object UUID.
        id: Uuid,
        /// Control points in order.
        points: Vec<crate::geometry::Point>,
        /// Stroke width in millimetres; zero means the KiCad default.
        #[serde(default)]
        width: f64,
        /// Whether the curve is filled.
        #[serde(default)]
        fill: bool,
        /// Source unmodelled fields.
        #[serde(default)]
        preserved: Vec<crate::PreservedNode>,
    },
    /// A rectangle.
    Rectangle {
        /// Stable object UUID.
        id: Uuid,
        /// First corner.
        start: crate::geometry::Point,
        /// Opposite corner.
        end: crate::geometry::Point,
        /// Stroke width in millimetres; zero means the KiCad default.
        #[serde(default)]
        width: f64,
        /// Whether the rectangle is filled.
        #[serde(default)]
        fill: bool,
        /// Source unmodelled fields.
        #[serde(default)]
        preserved: Vec<crate::PreservedNode>,
    },
    /// A circle.
    Circle {
        /// Stable object UUID.
        id: Uuid,
        /// Circle centre.
        center: crate::geometry::Point,
        /// Circle radius in millimetres.
        radius: f64,
        /// Stroke width in millimetres; zero means the KiCad default.
        #[serde(default)]
        width: f64,
        /// Whether the circle is filled.
        #[serde(default)]
        fill: bool,
        /// Source unmodelled fields.
        #[serde(default)]
        preserved: Vec<crate::PreservedNode>,
    },
    /// A circular arc through start, mid and end points.
    Arc {
        /// Stable object UUID.
        id: Uuid,
        /// Arc start point.
        start: crate::geometry::Point,
        /// Point on the arc.
        mid: crate::geometry::Point,
        /// Arc end point.
        end: crate::geometry::Point,
        /// Stroke width in millimetres; zero means the KiCad default.
        #[serde(default)]
        width: f64,
        /// Whether the arc is filled.
        #[serde(default)]
        fill: bool,
        /// Source unmodelled fields.
        #[serde(default)]
        preserved: Vec<crate::PreservedNode>,
    },
    /// A text note.
    Text {
        /// Stable object UUID.
        id: Uuid,
        /// Text content.
        text: String,
        /// Anchor position in schematic millimetres.
        position: crate::geometry::Point,
        /// Text rotation in degrees.
        #[serde(default)]
        rotation: f64,
        /// Text height in schematic millimetres.
        #[serde(default = "default_sheet_text_size")]
        font_size: f64,
        /// Source unmodelled fields.
        #[serde(default)]
        preserved: Vec<crate::PreservedNode>,
    },
    /// A bordered text box drawn on a sheet.
    TextBox {
        /// Stable object UUID.
        id: Uuid,
        /// Text content.
        text: String,
        /// Top-left corner in schematic millimetres.
        position: crate::geometry::Point,
        /// Box width and height in schematic millimetres.
        size: crate::geometry::Point,
        /// Text rotation in degrees.
        #[serde(default)]
        rotation: f64,
        /// Text height in schematic millimetres.
        #[serde(default = "default_sheet_text_size")]
        font_size: f64,
        /// Stroke width in millimetres; zero means the KiCad default.
        #[serde(default)]
        width: f64,
        /// Whether the box is filled.
        #[serde(default)]
        fill: bool,
        /// Source unmodelled fields.
        #[serde(default)]
        preserved: Vec<crate::PreservedNode>,
    },
    /// An embedded PNG bitmap image.
    Image {
        /// Stable object UUID.
        id: Uuid,
        /// Image anchor (top-left corner) in schematic millimetres.
        position: crate::geometry::Point,
        /// Scale factor; 1.0 draws at 300 DPI.
        #[serde(default = "default_sheet_image_scale")]
        scale: f64,
        /// Counter-clockwise rotation in degrees.
        #[serde(default)]
        rotation: f64,
        /// PNG image bytes encoded as base64 text.
        data: String,
        /// Source unmodelled fields.
        #[serde(default)]
        preserved: Vec<crate::PreservedNode>,
    },
    /// A table of text cells with borders and optional grid lines.
    Table {
        /// Stable object UUID.
        id: Uuid,
        /// Top-left table corner in schematic millimetres.
        position: crate::geometry::Point,
        /// Width of each column in millimetres, left to right.
        column_widths: Vec<f64>,
        /// Height of each row in millimetres, top to bottom.
        row_heights: Vec<f64>,
        /// Cells in row-major order. The count is rows times columns.
        cells: Vec<SheetTableCell>,
        /// Whether the outer table border is drawn.
        #[serde(default = "default_bool_true")]
        border_external: bool,
        /// Whether the line below the first row is drawn.
        #[serde(default = "default_bool_true")]
        border_header: bool,
        /// Whether row separator lines are drawn.
        #[serde(default = "default_bool_true")]
        separator_rows: bool,
        /// Whether column separator lines are drawn.
        #[serde(default = "default_bool_true")]
        separator_cols: bool,
        /// Outer border stroke width in millimetres; zero means default.
        #[serde(default)]
        border_width: f64,
        /// Grid separator stroke width in millimetres; zero means default.
        #[serde(default)]
        separator_width: f64,
        /// Source unmodelled fields.
        #[serde(default)]
        preserved: Vec<crate::PreservedNode>,
    },
}

fn default_bool_true() -> bool {
    true
}

/// One cell of a schematic text table.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SheetTableCell {
    /// Cell text.
    pub text: String,
    /// Number of columns this cell spans; zero marks a covered cell.
    #[serde(default = "default_table_span")]
    pub col_span: u32,
    /// Number of rows this cell spans; zero marks a covered cell.
    #[serde(default = "default_table_span")]
    pub row_span: u32,
    /// Cell text rotation in degrees.
    #[serde(default)]
    pub rotation: f64,
    /// Text height in millimetres.
    #[serde(default = "default_sheet_text_size")]
    pub font_size: f64,
}

fn default_table_span() -> u32 {
    1
}

fn default_sheet_image_scale() -> f64 {
    1.0
}

fn default_sheet_text_size() -> f64 {
    1.27
}

impl SheetGraphic {
    /// Stable UUID that identifies this graphic object.
    pub fn id(&self) -> Uuid {
        match self {
            Self::Polyline { id, .. }
            | Self::Bezier { id, .. }
            | Self::Rectangle { id, .. }
            | Self::Circle { id, .. }
            | Self::Arc { id, .. }
            | Self::Text { id, .. }
            | Self::TextBox { id, .. }
            | Self::Image { id, .. }
            | Self::Table { id, .. } => *id,
        }
    }

    /// Stroke width in millimetres; zero means the KiCad default.
    pub fn width(&self) -> f64 {
        match self {
            Self::Polyline { width, .. }
            | Self::Bezier { width, .. }
            | Self::Rectangle { width, .. }
            | Self::Circle { width, .. }
            | Self::Arc { width, .. }
            | Self::TextBox { width, .. } => *width,
            Self::Table { border_width, .. } => *border_width,
            Self::Text { .. } | Self::Image { .. } => 0.0,
        }
    }
}

impl SheetGraphic {
    /// Build a simple empty table with equal column and row sizes.
    pub fn new_table(
        id: Uuid,
        position: crate::geometry::Point,
        columns: usize,
        rows: usize,
    ) -> Self {
        let columns = columns.max(1);
        let rows = rows.max(1);
        Self::Table {
            id,
            position,
            column_widths: vec![20.32; columns],
            row_heights: vec![5.08; rows],
            cells: vec![SheetTableCell::default(); columns * rows],
            border_external: true,
            border_header: true,
            separator_rows: true,
            separator_cols: true,
            border_width: 0.0,
            separator_width: 0.0,
            preserved: Vec::new(),
        }
    }

    /// Total table size in millimetres.
    pub fn table_size(&self) -> Option<crate::geometry::Point> {
        let Self::Table { column_widths, row_heights, .. } = self else {
            return None;
        };
        Some(crate::geometry::Point::new(
            column_widths.iter().copied().sum(),
            row_heights.iter().copied().sum(),
        ))
    }

    /// Text of one table cell, addressed by row and column.
    pub fn table_cell(&self, row: usize, column: usize) -> Option<&SheetTableCell> {
        let Self::Table { column_widths, cells, .. } = self else {
            return None;
        };
        let columns = column_widths.len();
        if columns == 0 {
            return None;
        }
        cells.get(row.checked_mul(columns)?.checked_add(column)?)
    }

    /// Change the text of one table cell by row and column.
    pub fn set_table_cell_text(&mut self, row: usize, column: usize, text: &str) -> Option<bool> {
        let Self::Table { column_widths, cells, .. } = self else {
            return None;
        };
        let columns = column_widths.len();
        let index = row.checked_mul(columns)?.checked_add(column)?;
        let cell = cells.get_mut(index)?;
        if cell.text == text {
            return Some(false);
        }
        cell.text = text.to_string();
        Some(true)
    }
}

/// A label on a schematic sheet (net naming).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Label {
    pub id: uuid::Uuid,
    pub name: String,
    pub label_type: LabelType,
    pub position: LabelPosition,
    /// Source effects and other unmodelled fields.
    #[serde(default)]
    pub preserved: Vec<crate::PreservedNode>,
}

/// Type of label.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LabelType {
    #[default]
    Local,
    Global,
    Hierarchical,
    Power,
}

/// Position of a label on a schematic sheet.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct LabelPosition {
    pub x: f64,
    pub y: f64,
    pub rotation: f64,
}
