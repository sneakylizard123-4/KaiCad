//! Schematic sheet definitions for hierarchical designs.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A single schematic sheet in a hierarchical design.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Sheet {
    pub id: Uuid,
    pub name: String,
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
    /// Source document for a child sheet file, retained for bundle export.
    #[serde(default)]
    pub source: Option<crate::SourceDocument>,
}

fn default_sheet_pin_font_size() -> f64 {
    1.27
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
}

fn default_sheet_text_size() -> f64 {
    1.27
}

impl SheetGraphic {
    /// Stable UUID that identifies this graphic object.
    pub fn id(&self) -> Uuid {
        match self {
            Self::Polyline { id, .. }
            | Self::Rectangle { id, .. }
            | Self::Circle { id, .. }
            | Self::Arc { id, .. }
            | Self::Text { id, .. } => *id,
        }
    }

    /// Stroke width in millimetres; zero means the KiCad default.
    pub fn width(&self) -> f64 {
        match self {
            Self::Polyline { width, .. }
            | Self::Rectangle { width, .. }
            | Self::Circle { width, .. }
            | Self::Arc { width, .. } => *width,
            Self::Text { .. } => 0.0,
        }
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
