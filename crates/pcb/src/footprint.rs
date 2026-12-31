//! Footprint definitions and footprint libraries for PCB design.

use std::collections::HashSet;
use std::path::Path;

use uuid::Uuid;

use crate::board::{BoardGraphic, BoardGraphicKind};

/// A PCB footprint representing a component's physical dimensions and properties.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Footprint {
    /// Stable footprint UUID, preserved from KiCad or assigned deterministically.
    #[serde(default)]
    pub id: Uuid,
    pub name: String,
    pub reference_designator: String,
    /// Footprint value, for example a resistor value. Older documents load
    /// with an empty value.
    #[serde(default)]
    pub value: String,
    /// Placement origin on the board in millimetres. Pad coordinates are
    /// relative to this origin.
    #[serde(default)]
    pub position: core::Point,
    /// Footprint rotation in degrees, counter-clockwise about [`Self::position`].
    #[serde(default)]
    pub rotation: f64,
    /// Board side the footprint is placed on, for example `F.Cu` or `B.Cu`.
    #[serde(default = "default_footprint_layer")]
    pub layer: String,
    pub pad_positions: Vec<PadPosition>,
    pub outline: Outline,
    /// Footprint graphics in footprint-local coordinates.
    ///
    /// The renderer rotates these around [`Self::position`] and mirrors local
    /// `y` when the footprint is flipped to the other board side.
    #[serde(default)]
    pub graphics: Vec<BoardGraphic>,
    /// Placement of the reference designator field, when the source has one.
    #[serde(default)]
    pub reference_text: Option<FootprintText>,
    /// Placement of the value field, when the source has one.
    #[serde(default)]
    pub value_text: Option<FootprintText>,
    /// KiCad footprint link path, for example `/root-uuid/symbol-uuid`.
    ///
    /// Forward annotation writes the schematic symbol path here so later
    /// updates find the footprint by identity even when its reference
    /// changes. Older documents load with an empty path.
    #[serde(default)]
    pub path: String,
    /// Source constructs with no KaiCad model field, retained for export.
    #[serde(default)]
    pub preserved: Vec<core::PreservedNode>,
}

/// Placement and style of a footprint text field.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FootprintText {
    /// Text anchor in footprint-local millimetres.
    pub position: core::Point,
    /// Text angle in degrees relative to the footprint orientation.
    #[serde(default)]
    pub rotation: f64,
    /// Font height in millimetres.
    #[serde(default = "default_footprint_text_size")]
    pub size: f64,
    /// Stroke width in millimetres. Zero selects the KiCad default.
    #[serde(default)]
    pub thickness: f64,
    /// Pre-rendered glyph outline polygons for outline font text, in
    /// footprint-local millimetres.
    #[serde(default)]
    pub text_polygons: Vec<Vec<core::Point>>,
    /// Board layer id that holds the text.
    pub layer: u16,
    /// Whether the field is hidden.
    #[serde(default)]
    pub hidden: bool,
}

fn default_footprint_text_size() -> f64 {
    1.27
}

impl Default for FootprintText {
    fn default() -> Self {
        Self {
            position: core::Point::default(),
            rotation: 0.0,
            size: default_footprint_text_size(),
            thickness: 0.0,
            text_polygons: Vec::new(),
            layer: 37,
            hidden: false,
        }
    }
}

fn default_footprint_layer() -> String {
    "F.Cu".to_string()
}

impl Default for Footprint {
    fn default() -> Self {
        Self {
            id: Uuid::nil(),
            name: String::new(),
            reference_designator: String::new(),
            value: String::new(),
            position: core::Point::default(),
            rotation: 0.0,
            layer: default_footprint_layer(),
            pad_positions: Vec::new(),
            outline: Outline::default(),
            graphics: Vec::new(),
            reference_text: None,
            value_text: None,
            path: String::new(),
            preserved: Vec::new(),
        }
    }
}

/// Normalize an angle in degrees to the `0..360` range.
pub fn normalize_degrees(degrees: f64) -> f64 {
    degrees.rem_euclid(360.0)
}

/// Rotate a board-space offset by `degrees`, matching KiCad's board axes.
///
/// Board `y` grows downward. A positive angle rotates counter-clockwise on
/// screen: `(1, 0)` becomes `(0, -1)` at 90 degrees.
pub fn rotate_board_xy(x: f64, y: f64, degrees: f64) -> (f64, f64) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    (x * cos + y * sin, y * cos - x * sin)
}

/// Rotate a board-space point offset by `degrees`, matching KiCad's board axes.
pub fn rotate_board_point(point: core::Point, degrees: f64) -> core::Point {
    let (x, y) = rotate_board_xy(point.x, point.y, degrees);
    core::Point::new(x, y)
}

/// One footprint pad placed in board coordinates.
///
/// This is the single authoritative pad transform shared by the board model,
/// DRC, routing, rendering and editor snapping. Pad angles are absolute
/// board-frame angles, as stored by KiCad.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedPad {
    /// Stable id of the owning footprint.
    pub footprint_id: Uuid,
    /// Zero-based index of the pad inside the footprint.
    pub pad_index: usize,
    /// Owning footprint reference.
    pub reference: String,
    /// Pad number or name.
    pub number: String,
    /// Pad centre in board coordinates.
    pub center: core::Point,
    /// Pad orientation in board degrees.
    pub rotation: f64,
    /// Copper width in millimetres.
    pub width: f64,
    /// Copper height in millimetres.
    pub height: f64,
    /// Pad type.
    pub pad_type: PadType,
    /// Drill diameter for through-hole pads, when set.
    pub drill: Option<f64>,
    /// Assigned net, when one is set.
    pub net_id: Option<Uuid>,
    /// Shape-accurate copper outline in board coordinates.
    pub outline: Vec<core::Point>,
}

impl Footprint {
    /// Whether this footprint is placed on a bottom-side layer.
    pub fn is_bottom(&self) -> bool {
        self.layer.starts_with('B')
    }

    /// Rotate the footprint and all pad orientations by `degrees`.
    ///
    /// Pad positions stay in the footprint frame. Pad angles are absolute, so
    /// they change with the footprint orientation, matching KiCad.
    pub fn rotate_by(&mut self, degrees: f64) {
        if !degrees.is_finite() {
            return;
        }
        self.rotation = normalize_degrees(self.rotation + degrees);
        for pad in &mut self.pad_positions {
            if pad.rotation.is_finite() {
                pad.rotation = normalize_degrees(pad.rotation + degrees);
            }
        }
    }

    /// Flip the footprint to the other side of the board.
    ///
    /// Matches KiCad around the footprint origin: local `y` is mirrored, the
    /// footprint angle becomes `180 - angle` and pad angles become
    /// `180 - angle`.
    pub fn flip(&mut self) {
        self.layer = if self.is_bottom() { "F.Cu" } else { "B.Cu" }.to_string();
        if self.rotation.is_finite() {
            self.rotation = normalize_degrees(180.0 - self.rotation);
        }
        for pad in &mut self.pad_positions {
            pad.y = -pad.y;
            if pad.rotation.is_finite() {
                pad.rotation = normalize_degrees(180.0 - pad.rotation);
            }
        }
        for graphic in &mut self.graphics {
            flip_graphic_local(graphic);
        }
        for text in [self.reference_text.as_mut(), self.value_text.as_mut()].into_iter().flatten() {
            text.position.y = -text.position.y;
            if text.rotation.is_finite() {
                text.rotation = normalize_degrees(180.0 - text.rotation);
            }
            for polygon in &mut text.text_polygons {
                for point in polygon {
                    point.y = -point.y;
                }
            }
            text.layer = flip_layer_id(text.layer);
        }
    }

    /// Place one pad in board coordinates.
    pub fn placed_pad(&self, index: usize) -> Option<PlacedPad> {
        let pad = self.pad_positions.get(index)?;
        let (offset_x, offset_y) = rotate_board_xy(pad.x, pad.y, self.rotation);
        let center = core::Point::new(self.position.x + offset_x, self.position.y + offset_y);
        let outline = pad
            .base_outline()
            .into_iter()
            .map(|point| {
                let rotated = rotate_board_point(point, pad.rotation);
                core::Point::new(center.x + rotated.x, center.y + rotated.y)
            })
            .collect();
        Some(PlacedPad {
            footprint_id: self.id,
            pad_index: index,
            reference: self.reference_designator.clone(),
            number: pad.number.clone(),
            center,
            rotation: pad.rotation,
            width: pad.width,
            height: pad.height,
            pad_type: pad.pad_type,
            drill: pad.drill,
            net_id: pad.net_id,
            outline,
        })
    }

    /// Place every pad in board coordinates in footprint order.
    pub fn placed_pads(&self) -> Vec<PlacedPad> {
        (0..self.pad_positions.len()).filter_map(|index| self.placed_pad(index)).collect()
    }
}

/// Mirror one footprint-local graphic across the local `x` axis and swap its
/// top and bottom layer when the footprint flips sides.
fn flip_graphic_local(graphic: &mut BoardGraphic) {
    let mirror = |point: &mut core::Point| point.y = -point.y;
    match &mut graphic.kind {
        BoardGraphicKind::Line { start, end } | BoardGraphicKind::Rectangle { start, end } => {
            mirror(start);
            mirror(end);
        }
        BoardGraphicKind::Circle { center, end } => {
            mirror(center);
            mirror(end);
        }
        BoardGraphicKind::Arc { start, mid, end } => {
            mirror(start);
            mirror(mid);
            mirror(end);
        }
        BoardGraphicKind::Polygon { points } => {
            for point in points {
                mirror(point);
            }
        }
        BoardGraphicKind::Text { position, rotation, .. } => {
            mirror(position);
            if rotation.is_finite() {
                *rotation = normalize_degrees(180.0 - *rotation);
            }
            for polygon in &mut graphic.text_polygons {
                for point in polygon {
                    mirror(point);
                }
            }
        }
    }
    graphic.layer = flip_layer_id(graphic.layer);
}

/// Swap standard top/bottom layer ids; other layer ids stay unchanged.
fn flip_layer_id(layer: u16) -> u16 {
    match layer {
        0 => 31,
        31 => 0,
        32 => 33,
        33 => 32,
        34 => 35,
        35 => 34,
        36 => 37,
        37 => 36,
        38 => 39,
        39 => 38,
        46 => 47,
        47 => 46,
        48 => 49,
        49 => 48,
        other => other,
    }
}

fn default_pad_width() -> f64 {
    1.0
}

fn default_pad_height() -> f64 {
    1.0
}

/// A single pad position on a footprint.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PadPosition {
    /// Pad number or name from the footprint, for example `1` or `A1`.
    ///
    /// Older KaiCad documents and programmatically created pads load with an
    /// empty number; exporters generate one from the pad index in that case.
    #[serde(default)]
    pub number: String,
    pub x: f64,
    pub y: f64,
    pub pad_type: PadType,
    /// Copper width of the pad in millimetres.
    #[serde(default = "default_pad_width")]
    pub width: f64,
    /// Copper height of the pad in millimetres.
    #[serde(default = "default_pad_height")]
    pub height: f64,
    /// Pad rotation in degrees, counter-clockwise about its centre.
    /// Older documents load with zero rotation.
    #[serde(default)]
    pub rotation: f64,
    /// Net this pad belongs to, when one is assigned.
    #[serde(default)]
    pub net_id: Option<uuid::Uuid>,
    /// Source pad shape, for example `rect`, `roundrect` or `custom`.
    #[serde(default = "default_pad_shape")]
    pub shape: String,
    /// Source pad kind, for example `smd`, `thru_hole` or `np_thru_hole`.
    /// An empty value is derived from [`PadPosition::pad_type`].
    #[serde(default)]
    pub kind: String,
    /// Corner radius ratio for `roundrect` pads, as stored by KiCad.
    #[serde(default)]
    pub roundrect_ratio: Option<f64>,
    /// Corner delta for `trapezoid` pads, as stored by KiCad.
    #[serde(default)]
    pub trapezoid_delta: Option<core::Point>,
    /// Drill diameter in millimetres for through-hole pads. `None` has no hole.
    #[serde(default)]
    pub drill: Option<f64>,
    /// KiCad `remove_unused_layers`: remove copper on unconnected inner layers.
    #[serde(default)]
    pub remove_unused_layers: bool,
    /// KiCad `keep_end_layers`: keep the first and last copper layers when
    /// unused-layer removal is active.
    #[serde(default)]
    pub keep_end_layers: bool,
    /// Copper layers explicitly listed by KiCad `zone_layer_connections`.
    #[serde(default)]
    pub zone_layer_connections: Vec<u16>,
    /// Source constructs with no KaiCad model field, retained for export.
    #[serde(default)]
    pub preserved: Vec<core::PreservedNode>,
}

fn default_pad_shape() -> String {
    "rect".to_string()
}

impl Default for PadPosition {
    fn default() -> Self {
        Self {
            number: String::new(),
            x: 0.0,
            y: 0.0,
            pad_type: PadType::default(),
            width: default_pad_width(),
            height: default_pad_height(),
            rotation: 0.0,
            net_id: None,
            shape: default_pad_shape(),
            kind: String::new(),
            roundrect_ratio: None,
            trapezoid_delta: None,
            drill: None,
            remove_unused_layers: false,
            keep_end_layers: false,
            zone_layer_connections: Vec::new(),
            preserved: Vec::new(),
        }
    }
}

/// Copper shape of a pad.
///
/// The source spelling is retained in [`PadPosition::shape`]; this enum gives
/// the DRC and routing code one exhaustive set of shapes to work with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadShape {
    /// Axis-aligned or rotated rectangle.
    Rect,
    /// Rectangle with rounded corners.
    RoundRect,
    /// Circle or ellipse.
    Circle,
    /// Stadium/oblong shape.
    Oval,
    /// Trapezoid from a rectangle delta.
    Trapezoid,
    /// Custom primitives; DRC uses the pad's bounding rectangle.
    Custom,
    /// An unrecognised source spelling, treated as a rectangle.
    Other,
}

impl PadPosition {
    /// Classify the source pad shape.
    pub fn shape_kind(&self) -> PadShape {
        match self.shape.as_str() {
            "rect" | "rectangle" => PadShape::Rect,
            "roundrect" => PadShape::RoundRect,
            "circle" | "ellipse" => PadShape::Circle,
            "oval" => PadShape::Oval,
            "trapezoid" => PadShape::Trapezoid,
            "custom" => PadShape::Custom,
            _ => PadShape::Other,
        }
    }

    /// Pad copper outline in footprint-local coordinates.
    ///
    /// The outline follows the source shape for rectangles, rounded
    /// rectangles, circles, ovals and trapezoids. Custom pads use their
    /// bounding rectangle because their primitives remain source-preserved;
    /// the DRC reports that approximation separately.
    pub fn local_outline(&self) -> Vec<core::Point> {
        self.base_outline()
            .into_iter()
            .map(|point| rotate_board_point(point, self.rotation))
            .collect()
    }

    /// Unrotated pad outline in pad-local coordinates.
    pub(crate) fn base_outline(&self) -> Vec<core::Point> {
        if !self.width.is_finite()
            || !self.height.is_finite()
            || self.width <= 0.0
            || self.height <= 0.0
        {
            return Vec::new();
        }
        let half_width = self.width / 2.0;
        let half_height = self.height / 2.0;
        match self.shape_kind() {
            PadShape::Rect | PadShape::Custom | PadShape::Other => vec![
                core::Point::new(-half_width, -half_height),
                core::Point::new(half_width, -half_height),
                core::Point::new(half_width, half_height),
                core::Point::new(-half_width, half_height),
            ],
            PadShape::RoundRect => {
                let radius = self.roundrect_ratio.unwrap_or(0.25).clamp(0.0, 0.5)
                    * self.width.min(self.height);
                rounded_rectangle_outline(half_width, half_height, radius)
            }
            PadShape::Circle => ellipse_outline(half_width, half_height, 24),
            PadShape::Oval => oval_outline(half_width, half_height),
            PadShape::Trapezoid => {
                let delta = self.trapezoid_delta.unwrap_or_default();
                let dx = (delta.x / 2.0).clamp(-half_width, half_width);
                let dy = (delta.y / 2.0).clamp(-half_height, half_height);
                vec![
                    core::Point::new(-half_width + dx, -half_height - dy),
                    core::Point::new(half_width - dx, -half_height + dy),
                    core::Point::new(half_width + dx, half_height - dy),
                    core::Point::new(-half_width - dx, half_height + dy),
                ]
            }
        }
    }
}

fn ellipse_outline(rx: f64, ry: f64, segments: usize) -> Vec<core::Point> {
    (0..segments)
        .map(|index| {
            let angle = std::f64::consts::TAU * index as f64 / segments as f64;
            core::Point::new(rx * angle.cos(), ry * angle.sin())
        })
        .collect()
}

fn oval_outline(half_width: f64, half_height: f64) -> Vec<core::Point> {
    let radius = half_width.min(half_height);
    let (offset_x, offset_y) = if half_width >= half_height {
        (half_width - radius, 0.0)
    } else {
        (0.0, half_height - radius)
    };
    let mut points = Vec::with_capacity(24);
    for index in 0..12 {
        let angle = -std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * index as f64 / 11.0;
        points.push(core::Point::new(
            offset_x + radius * angle.cos(),
            offset_y + radius * angle.sin(),
        ));
    }
    for index in 0..12 {
        let angle = std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * index as f64 / 11.0;
        points.push(core::Point::new(
            -offset_x + radius * angle.cos(),
            -offset_y + radius * angle.sin(),
        ));
    }
    points
}

fn rounded_rectangle_outline(half_width: f64, half_height: f64, radius: f64) -> Vec<core::Point> {
    let radius = radius.min(half_width).min(half_height);
    if radius <= 0.0 {
        return vec![
            core::Point::new(-half_width, -half_height),
            core::Point::new(half_width, -half_height),
            core::Point::new(half_width, half_height),
            core::Point::new(-half_width, half_height),
        ];
    }
    let inner_x = (half_width - radius).max(0.0);
    let inner_y = (half_height - radius).max(0.0);
    let mut points = Vec::with_capacity(24);
    for (cx, cy, start) in [
        (inner_x, inner_y, 0.0),
        (-inner_x, inner_y, std::f64::consts::FRAC_PI_2),
        (-inner_x, -inner_y, std::f64::consts::PI),
        (inner_x, -inner_y, 3.0 * std::f64::consts::FRAC_PI_2),
    ] {
        for index in 0..6 {
            let angle = start + std::f64::consts::FRAC_PI_2 * index as f64 / 5.0;
            points.push(core::Point::new(cx + radius * angle.cos(), cy + radius * angle.sin()));
        }
    }
    points
}

/// Type of pad (e.g., through-hole, surface-mount, etc.).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PadType {
    #[default]
    ThroughHole,
    SurfaceMount,
    Tented,
}

/// Outline definition for a footprint.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Outline {
    pub shape: OutlineShape,
    pub copper: bool,
}

/// Shape of the footprint outline.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum OutlineShape {
    Rectangle { x: f64, y: f64, width: f64, height: f64 },
    RoundedRectangle { x: f64, y: f64, width: f64, height: f64, radius: f64 },
}

impl Default for OutlineShape {
    fn default() -> Self {
        Self::Rectangle { x: 0.0, y: 0.0, width: 1.0, height: 1.0 }
    }
}

impl OutlineShape {
    /// Construct an axis-aligned rectangular outline.
    pub fn rectangle(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self::Rectangle { x, y, width, height }
    }

    /// Construct a rectangular outline with rounded corners of the given radius.
    pub fn rounded_rectangle(x: f64, y: f64, width: f64, height: f64, radius: f64) -> Self {
        Self::RoundedRectangle { x, y, width, height, radius }
    }
}

/// A named collection of footprints stored as KaiCad's own JSON.
///
/// This is KaiCad's library container; KiCad `.kicad_mod` interchange lives in
/// the `kicad-parser` crate, and the in-memory types stay authoritative.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct FootprintLibrary {
    pub name: String,
    pub footprints: Vec<Footprint>,
}

impl FootprintLibrary {
    /// Footprints sorted by `(name, reference_designator)`.
    ///
    /// The library itself keeps insertion order; this is a stable view for
    /// display and export.
    pub fn sorted(&self) -> Vec<&Footprint> {
        let mut footprints: Vec<&Footprint> = self.footprints.iter().collect();
        footprints.sort_by(|left, right| {
            left.name
                .cmp(&right.name)
                .then(left.reference_designator.cmp(&right.reference_designator))
        });
        footprints
    }

    /// Look up a footprint by exact name.
    pub fn find(&self, name: &str) -> Option<&Footprint> {
        self.footprints.iter().find(|footprint| footprint.name == name)
    }

    /// Serialize as pretty JSON with exactly one trailing newline.
    pub fn to_json(&self) -> Result<String, FootprintLibraryError> {
        let mut json = serde_json::to_string_pretty(self)?;
        json.push('\n');
        Ok(json)
    }

    /// Parse a library document, rejecting duplicate footprint names.
    pub fn from_json(json: &str) -> Result<Self, FootprintLibraryError> {
        let library: Self = serde_json::from_str(json)?;

        let mut names = HashSet::new();
        for footprint in &library.footprints {
            if !names.insert(footprint.name.as_str()) {
                return Err(FootprintLibraryError::Duplicate(footprint.name.clone()));
            }
        }
        Ok(library)
    }

    /// Write the library to `path`, creating parent directories as needed.
    ///
    /// The file is written from [`FootprintLibrary::to_json`], so the bytes are
    /// identical to the serialized form and stable across runs.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), FootprintLibraryError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        std::fs::write(path, self.to_json()?)?;
        Ok(())
    }

    /// Load a library from `path`.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, FootprintLibraryError> {
        let json = std::fs::read_to_string(path)?;
        Self::from_json(&json)
    }
}

/// Failure while reading or writing a [`FootprintLibrary`].
#[derive(Debug)]
pub enum FootprintLibraryError {
    /// The document is not valid footprint-library JSON.
    Json(serde_json::Error),
    /// The file could not be read or written.
    Io(std::io::Error),
    /// Two footprints in the document share a name.
    Duplicate(String),
}

impl std::fmt::Display for FootprintLibraryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(error) => write!(formatter, "invalid footprint library JSON: {error}"),
            Self::Io(error) => write!(formatter, "footprint library I/O failed: {error}"),
            Self::Duplicate(name) => write!(formatter, "duplicate footprint name: {name:?}"),
        }
    }
}

impl std::error::Error for FootprintLibraryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json(error) => Some(error),
            Self::Io(error) => Some(error),
            Self::Duplicate(_) => None,
        }
    }
}

impl From<serde_json::Error> for FootprintLibraryError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

impl From<std::io::Error> for FootprintLibraryError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Footprint, FootprintLibrary, FootprintLibraryError, OutlineShape, PadPosition, PadType,
    };

    fn sample_footprint(name: &str, reference_designator: &str) -> Footprint {
        Footprint {
            name: name.to_string(),
            reference_designator: reference_designator.to_string(),
            pad_positions: vec![
                PadPosition {
                    x: -0.8,
                    y: 0.0,
                    pad_type: PadType::SurfaceMount,
                    ..PadPosition::default()
                },
                PadPosition {
                    x: 0.8,
                    y: 0.0,
                    pad_type: PadType::SurfaceMount,
                    ..PadPosition::default()
                },
            ],
            outline: super::Outline {
                shape: OutlineShape::rounded_rectangle(-1.6, -0.8, 3.2, 1.6, 0.2),
                copper: false,
            },
            ..Footprint::default()
        }
    }

    fn sample_library() -> FootprintLibrary {
        FootprintLibrary {
            name: "Smoke".to_string(),
            footprints: vec![
                sample_footprint("R_0603", "R"),
                sample_footprint("C_0603", "C"),
                sample_footprint("R_0603", "R_ALT"),
            ],
        }
    }

    #[test]
    fn rectangle_stores_dimensions() {
        match OutlineShape::rectangle(1.0, 2.0, 3.0, 4.0) {
            OutlineShape::Rectangle { x, y, width, height } => {
                assert_eq!(x, 1.0);
                assert_eq!(y, 2.0);
                assert_eq!(width, 3.0);
                assert_eq!(height, 4.0);
            }
            other => panic!("expected Rectangle, got {other:?}"),
        }
    }

    #[test]
    fn rounded_rectangle_stores_dimensions_and_radius() {
        match OutlineShape::rounded_rectangle(1.0, 2.0, 3.0, 4.0, 0.5) {
            OutlineShape::RoundedRectangle { x, y, width, height, radius } => {
                assert_eq!(x, 1.0);
                assert_eq!(y, 2.0);
                assert_eq!(width, 3.0);
                assert_eq!(height, 4.0);
                assert_eq!(radius, 0.5);
            }
            other => panic!("expected RoundedRectangle, got {other:?}"),
        }
    }

    #[test]
    fn sorted_and_find_are_deterministic() {
        let library = sample_library();

        let names: Vec<&str> =
            library.sorted().iter().map(|footprint| footprint.name.as_str()).collect();
        assert_eq!(names, ["C_0603", "R_0603", "R_0603"]);

        let found = library.find("R_0603").expect("R_0603 exists");
        assert_eq!(found.reference_designator, "R");
        assert!(library.find("missing").is_none());
    }

    #[test]
    fn json_round_trip_preserves_footprints_pads_and_outlines() {
        let library = FootprintLibrary {
            name: "Smoke".to_string(),
            footprints: vec![sample_footprint("R_0603", "R")],
        };

        let json = library.to_json().expect("serialize library");
        assert!(json.ends_with('\n'));
        assert!(!json.ends_with("\n\n"));

        let restored = FootprintLibrary::from_json(&json).expect("parse library");
        assert_eq!(restored.name, "Smoke");
        assert_eq!(restored.footprints.len(), 1);

        let footprint = &restored.footprints[0];
        assert_eq!(footprint.name, "R_0603");
        assert_eq!(footprint.pad_positions.len(), 2);
        assert_eq!(footprint.pad_positions[0].x, -0.8);
        assert_eq!(footprint.pad_positions[1].pad_type, PadType::SurfaceMount);
        assert!(matches!(
            footprint.outline.shape,
            OutlineShape::RoundedRectangle { radius, .. } if radius == 0.2
        ));
    }

    #[test]
    fn empty_library_round_trips() {
        let library = FootprintLibrary::default();

        let json = library.to_json().expect("serialize empty library");
        let restored = FootprintLibrary::from_json(&json).expect("parse empty library");

        assert!(restored.name.is_empty());
        assert!(restored.footprints.is_empty());
    }

    #[test]
    fn from_json_rejects_duplicate_names_and_malformed_input() {
        let library = sample_library();
        let json = library.to_json().expect("serialize library");

        match FootprintLibrary::from_json(&json) {
            Err(FootprintLibraryError::Duplicate(name)) => assert_eq!(name, "R_0603"),
            other => panic!("expected a duplicate-name error, got {other:?}"),
        }

        assert!(matches!(
            FootprintLibrary::from_json("not json"),
            Err(FootprintLibraryError::Json(_))
        ));
        assert!(matches!(
            FootprintLibrary::from_json(r#"{"name":"x","footprints":[{"pads":[]}]}"#),
            Err(FootprintLibraryError::Json(_))
        ));
    }

    #[test]
    fn save_and_load_round_trip_through_a_directory() {
        let library = FootprintLibrary {
            name: "Saved".to_string(),
            footprints: vec![sample_footprint("R_0402", "R")],
        };
        let directory =
            std::env::temp_dir().join(format!("kaicad-footprint-test-{}", uuid::Uuid::new_v4()));
        let path = directory.join("nested/library.json");

        library.save(&path).expect("save library");
        assert!(path.exists());

        let loaded = FootprintLibrary::load(&path).expect("load library");
        assert_eq!(loaded.name, "Saved");
        assert_eq!(loaded.footprints.len(), 1);
        assert_eq!(loaded.footprints[0].pad_positions.len(), 2);

        std::fs::remove_dir_all(&directory).expect("clean up temp directory");
    }

    #[test]
    fn pad_dimensions_default_and_load_from_old_json() {
        let pad = PadPosition::default();
        assert_eq!(pad.width, 1.0);
        assert_eq!(pad.height, 1.0);
        assert!(pad.net_id.is_none());

        let footprint: Footprint = serde_json::from_str(
            r#"{"name":"R","reference_designator":"R1","pad_positions":[{"x":0.0,"y":0.0,"pad_type":"SurfaceMount"}],"outline":{"shape":{"Rectangle":{"x":0.0,"y":0.0,"width":1.0,"height":1.0}},"copper":false}}"#,
        )
        .expect("old footprint JSON should load");

        assert_eq!(footprint.position, core::Point::default());
        assert_eq!(footprint.pad_positions[0].width, 1.0);
        assert_eq!(footprint.pad_positions[0].height, 1.0);
        assert!(footprint.pad_positions[0].net_id.is_none());
        assert_eq!(footprint.pad_positions[0].rotation, 0.0);
    }

    #[test]
    fn pad_rotation_round_trips_and_defaults_to_zero() {
        let pad = PadPosition { rotation: 45.0, ..PadPosition::default() };
        let json = serde_json::to_string(&pad).expect("pad serializes");
        let restored: PadPosition = serde_json::from_str(&json).expect("pad parses");
        assert_eq!(restored.rotation, 45.0);

        let legacy = PadPosition::default();
        assert_eq!(legacy.rotation, 0.0);
        assert!(legacy.number.is_empty());
    }

    #[test]
    fn pad_numbers_round_trip_and_default_for_old_documents() {
        let pad = PadPosition { number: "A1".to_string(), ..PadPosition::default() };
        let json = serde_json::to_string(&pad).expect("pad serializes");
        let restored: PadPosition = serde_json::from_str(&json).expect("pad parses");
        assert_eq!(restored.number, "A1");

        let mut value = serde_json::to_value(&pad).expect("pad serializes");
        value.as_object_mut().expect("pad is an object").remove("number");
        let old: PadPosition = serde_json::from_value(value).expect("old pad parses");
        assert!(old.number.is_empty());
    }

    #[test]
    fn footprint_ids_default_to_nil_and_load_from_old_json() {
        assert!(Footprint::default().id.is_nil());
        let footprint: Footprint = serde_json::from_str(
            r#"{"name":"R","reference_designator":"R1","pad_positions":[],"outline":{"shape":{"Rectangle":{"x":0.0,"y":0.0,"width":1.0,"height":1.0}},"copper":false}}"#,
        )
        .expect("old footprint JSON loads");
        assert!(footprint.id.is_nil());
    }

    #[test]
    fn placed_pads_follow_kicad_rotation_and_flip_rules() {
        let mut footprint = Footprint {
            name: "T".into(),
            reference_designator: "U1".into(),
            position: core::Point::new(25.0, 15.0),
            rotation: 90.0,
            pad_positions: vec![PadPosition {
                number: "1".into(),
                x: 1.0,
                y: 2.0,
                pad_type: PadType::SurfaceMount,
                width: 2.0,
                height: 1.0,
                rotation: 0.0,
                ..PadPosition::default()
            }],
            ..Footprint::default()
        };
        let placed = footprint.placed_pad(0).expect("placed pad");
        assert!((placed.center.x - 27.0).abs() < 1e-9);
        assert!((placed.center.y - 14.0).abs() < 1e-9);
        assert_eq!(placed.rotation, 0.0);

        footprint.rotate_by(90.0);
        assert_eq!(footprint.rotation, 180.0);
        assert_eq!(footprint.pad_positions[0].rotation, 90.0);
        let rotated = footprint.placed_pad(0).expect("rotated pad");
        assert!((rotated.center.x - 24.0).abs() < 1e-9);
        assert!((rotated.center.y - 13.0).abs() < 1e-9);
        assert_eq!(rotated.rotation, 90.0);

        footprint.rotation = 0.0;
        footprint.position = core::Point::new(10.0, 10.0);
        footprint.pad_positions[0].rotation = 0.0;
        footprint.flip();
        assert_eq!(footprint.layer, "B.Cu");
        assert_eq!(footprint.rotation, 180.0);
        assert_eq!(footprint.pad_positions[0].y, -2.0);
        assert_eq!(footprint.pad_positions[0].rotation, 180.0);
        let flipped = footprint.placed_pad(0).expect("flipped pad");
        assert!((flipped.center.x - 9.0).abs() < 1e-9);
        assert!((flipped.center.y - 12.0).abs() < 1e-9);
        assert_eq!(flipped.rotation, 180.0);
    }

    #[test]
    fn flip_mirrors_graphics_and_field_text_to_the_back_layers() {
        let mut footprint = Footprint {
            reference_designator: "R1".into(),
            position: core::Point::new(10.0, 10.0),
            graphics: vec![
                super::BoardGraphic {
                    layer: 37,
                    kind: super::BoardGraphicKind::Line {
                        start: core::Point::new(-1.0, 2.0),
                        end: core::Point::new(1.0, -2.0),
                    },
                    ..super::BoardGraphic::default()
                },
                super::BoardGraphic {
                    layer: 37,
                    kind: super::BoardGraphicKind::Text {
                        text: "USER".into(),
                        position: core::Point::new(1.0, 2.0),
                        rotation: 15.0,
                    },
                    text_polygons: vec![vec![core::Point::new(0.0, 1.5)]],
                    ..super::BoardGraphic::default()
                },
            ],
            reference_text: Some(super::FootprintText {
                position: core::Point::new(0.0, -2.0),
                rotation: 30.0,
                text_polygons: vec![vec![core::Point::new(0.0, 1.5)]],
                layer: 37,
                ..super::FootprintText::default()
            }),
            ..Footprint::default()
        };
        footprint.flip();
        assert_eq!(footprint.graphics[0].layer, 36);
        match &footprint.graphics[0].kind {
            super::BoardGraphicKind::Line { start, end } => {
                assert_eq!(*start, core::Point::new(-1.0, -2.0));
                assert_eq!(*end, core::Point::new(1.0, 2.0));
            }
            other => panic!("expected line, got {other:?}"),
        }
        assert_eq!(footprint.graphics[1].layer, 36);
        assert_eq!(footprint.graphics[1].text_polygons[0][0], core::Point::new(0.0, -1.5));
        match &footprint.graphics[1].kind {
            super::BoardGraphicKind::Text { position, rotation, .. } => {
                assert_eq!(*position, core::Point::new(1.0, -2.0));
                assert_eq!(*rotation, 165.0);
            }
            other => panic!("expected text, got {other:?}"),
        }
        let text = footprint.reference_text.as_ref().expect("reference text");
        assert_eq!(text.layer, 36);
        assert_eq!(text.position, core::Point::new(0.0, 2.0));
        assert_eq!(text.rotation, 150.0);
        assert_eq!(text.text_polygons[0][0], core::Point::new(0.0, -1.5));
    }
}
