//! Symbol definitions for schematic components.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Point;

/// KiCad's default pin length (100 mil), in millimetres.
pub const DEFAULT_PIN_LENGTH: f64 = 2.54;
/// KiCad's default pin-name offset (20 mil), in millimetres.
pub const DEFAULT_PIN_NAME_OFFSET: f64 = 0.508;
/// KiCad's default symbol stroke width (6 mil), in millimetres.
pub const DEFAULT_SYMBOL_STROKE_WIDTH: f64 = 0.1524;

const fn default_true() -> bool {
    true
}

const fn default_unit() -> u32 {
    1
}

const fn default_body_style() -> u32 {
    1
}

const fn default_pin_length() -> f64 {
    DEFAULT_PIN_LENGTH
}

const fn default_pin_name_offset() -> f64 {
    DEFAULT_PIN_NAME_OFFSET
}

const fn default_stroke_width() -> f64 {
    DEFAULT_SYMBOL_STROKE_WIDTH
}

const fn default_graphic_text_size() -> f64 {
    1.27
}

/// A schematic symbol with pins and visual representation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Symbol {
    pub id: Uuid,
    pub name: String,
    pub pins: Vec<Pin>,
    pub library: String,
    /// Draw items in raw KiCad library coordinates.
    #[serde(default)]
    pub graphics: Vec<SymbolGraphic>,
    #[serde(default = "default_true")]
    pub pin_names_visible: bool,
    #[serde(default = "default_true")]
    pub pin_numbers_visible: bool,
    /// Distance between a pin and its name, in millimetres.
    #[serde(default = "default_pin_name_offset")]
    pub pin_name_offset: f64,
    /// Library-defined fields such as Reference, Value and Footprint.
    #[serde(default)]
    pub properties: Vec<crate::component::ComponentProperty>,
    /// Whether this symbol is a KiCad power symbol.
    #[serde(default)]
    pub power: bool,
    /// Whether a power symbol is marked global (`(power global)`).
    #[serde(default)]
    pub power_global: bool,
    /// Files embedded in the symbol definition, such as models or datasheets.
    #[serde(default)]
    pub embedded_files: Vec<SymbolEmbeddedFile>,
}

impl Default for Symbol {
    fn default() -> Self {
        Self {
            id: Uuid::nil(),
            name: String::new(),
            pins: Vec::new(),
            library: String::new(),
            graphics: Vec::new(),
            pin_names_visible: true,
            pin_numbers_visible: true,
            pin_name_offset: DEFAULT_PIN_NAME_OFFSET,
            properties: Vec::new(),
            power: false,
            power_global: false,
            embedded_files: Vec::new(),
        }
    }
}

/// A file embedded in a symbol definition.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolEmbeddedFile {
    /// File name stored in the library.
    pub name: String,
    /// MIME type stored with the file.
    #[serde(default)]
    pub file_type: String,
    /// File bytes encoded as base64 text.
    #[serde(default)]
    pub data: String,
}

/// A supported symbol draw item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SymbolGraphic {
    Rectangle {
        start: Point,
        end: Point,
        #[serde(default)]
        style: SymbolGraphicStyle,
    },
    Polyline {
        points: Vec<Point>,
        #[serde(default)]
        style: SymbolGraphicStyle,
    },
    Circle {
        center: Point,
        radius: f64,
        #[serde(default)]
        style: SymbolGraphicStyle,
    },
    Arc {
        start: Point,
        mid: Point,
        end: Point,
        #[serde(default)]
        style: SymbolGraphicStyle,
    },
    Text {
        text: String,
        position: Point,
        /// Text rotation in degrees counter-clockwise in library space.
        #[serde(default)]
        rotation: f64,
        /// Text height in millimetres.
        #[serde(default = "default_graphic_text_size")]
        font_size: f64,
        #[serde(default)]
        justify_left: bool,
        #[serde(default)]
        justify_right: bool,
        #[serde(default)]
        justify_top: bool,
        #[serde(default)]
        justify_bottom: bool,
        #[serde(default)]
        hidden: bool,
        #[serde(default)]
        style: SymbolGraphicStyle,
    },
}

impl SymbolGraphic {
    /// Unit, body-style, stroke and fill shared by every draw item.
    pub const fn style(&self) -> &SymbolGraphicStyle {
        match self {
            Self::Rectangle { style, .. }
            | Self::Polyline { style, .. }
            | Self::Circle { style, .. }
            | Self::Arc { style, .. }
            | Self::Text { style, .. } => style,
        }
    }

    /// Mutable unit, body-style, stroke and fill shared by every draw item.
    pub fn style_mut(&mut self) -> &mut SymbolGraphicStyle {
        match self {
            Self::Rectangle { style, .. }
            | Self::Polyline { style, .. }
            | Self::Circle { style, .. }
            | Self::Arc { style, .. }
            | Self::Text { style, .. } => style,
        }
    }
}

/// Presentation and unit selection for a symbol draw item.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SymbolGraphicStyle {
    /// Symbol unit; zero applies to every unit.
    #[serde(default = "default_unit")]
    pub unit: u32,
    /// Body style; zero applies to every body style.
    #[serde(default = "default_body_style")]
    pub body_style: u32,
    /// Stroke width in millimetres. Zero retains KiCad's default-width meaning.
    #[serde(default = "default_stroke_width")]
    pub stroke_width: f64,
    #[serde(default)]
    pub fill: SymbolFill,
}

impl Default for SymbolGraphicStyle {
    fn default() -> Self {
        Self {
            unit: 1,
            body_style: 1,
            stroke_width: DEFAULT_SYMBOL_STROKE_WIDTH,
            fill: SymbolFill::None,
        }
    }
}

/// Supported KiCad symbol fill modes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SymbolFill {
    #[default]
    None,
    /// Fill using the symbol outline color.
    Outline,
    /// Fill using KiCad's pale symbol-body background color.
    Background,
}

/// A single pin on a schematic symbol.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pin {
    pub id: Uuid,
    pub number: String,
    pub name: String,
    pub electrical_type: PinType,
    pub position: PinPosition,
    pub direction: PinDirection,
    /// Pin length in millimetres.
    #[serde(default = "default_pin_length")]
    pub length: f64,
    /// Symbol unit; zero applies to every unit.
    #[serde(default = "default_unit")]
    pub unit: u32,
    /// Body style; zero applies to every body style.
    #[serde(default = "default_body_style")]
    pub body_style: u32,
    #[serde(default)]
    pub graphic: PinGraphic,
    #[serde(default = "default_true")]
    pub visible: bool,
    /// Zero-based occurrence in the source symbol, including duplicate numbers.
    #[serde(default)]
    pub source_ordinal: usize,
    /// Alternate pin functions defined by the library symbol.
    #[serde(default)]
    pub alternates: Vec<PinAlternate>,
}

impl Default for Pin {
    fn default() -> Self {
        Self {
            id: Uuid::nil(),
            number: String::new(),
            name: String::new(),
            electrical_type: PinType::Unspecified,
            position: PinPosition::default(),
            direction: PinDirection::Unspecified,
            length: DEFAULT_PIN_LENGTH,
            unit: 1,
            body_style: 1,
            graphic: PinGraphic::Line,
            visible: true,
            source_ordinal: 0,
            alternates: Vec::new(),
        }
    }
}

impl Pin {
    /// Return the body-side end of this pin in raw KiCad library coordinates.
    ///
    /// KiCad's connection point is [`Pin::position`]. The root is one pin length
    /// along its orientation, with library Y increasing upwards.
    pub fn root_in_library(&self) -> Point {
        let (x, y) = (self.position.x, self.position.y);
        match self.position.angle {
            0.0 => Point::new(x + self.length, y),
            90.0 => Point::new(x, y + self.length),
            180.0 => Point::new(x - self.length, y),
            270.0 => Point::new(x, y - self.length),
            angle => {
                let radians = angle.to_radians();
                Point::new(x + self.length * radians.cos(), y + self.length * radians.sin())
            }
        }
    }
}

/// Graphic decoration at a pin's connection end.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PinGraphic {
    #[default]
    Line,
    Inverted,
    /// Clock wedge at the body end of the pin.
    Clock,
    /// Inverted bubble with a clock wedge.
    InvertedClock,
    /// Low-level input marker.
    InputLow,
    /// Clock marker for a low-level clock pin.
    ClockLow,
    /// Low-level output marker.
    OutputLow,
    /// Clock marker drawn on the pin edge.
    EdgeClockHigh,
    /// Non-logic X marker.
    NonLogic,
    /// A source shape outside the bounded renderer. The pin line and electrical
    /// semantics remain available, but the decoration is not approximated.
    Unsupported(String),
}

/// An alternate pin function with its own name and electrical type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinAlternate {
    pub name: String,
    #[serde(default)]
    pub electrical_type: PinType,
}

/// Electrical type of a pin.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PinType {
    #[default]
    Unspecified,
    Input,
    Output,
    Bidirectional,
    Passive,
    /// KiCad `power_in` pin.
    Power,
    /// KiCad `power_out` pin.
    PowerOut,
    OpenCollector,
    OpenEmitter,
    TriState,
    /// A pin that may be left unconnected (KiCad `free`).
    Free,
    /// A pin that must not be connected (KiCad `no_connect`).
    NoConnect,
}

/// Position of a pin on a symbol.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct PinPosition {
    pub x: f64,
    pub y: f64,
    pub angle: f64,
}

/// Direction of a pin on a symbol.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub enum PinDirection {
    #[default]
    In,
    Out,
    InOut,
    Unspecified,
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_PIN_NAME_OFFSET, Pin, PinGraphic, PinPosition, Symbol};
    use crate::Point;

    #[test]
    fn pin_roots_use_raw_library_coordinates() {
        let cases = [
            (0.0, Point::new(3.0, 1.0)),
            (90.0, Point::new(2.0, 2.0)),
            (180.0, Point::new(1.0, 1.0)),
            (270.0, Point::new(2.0, 0.0)),
        ];
        for (angle, expected) in cases {
            let pin = Pin {
                length: 1.0,
                position: PinPosition { x: 2.0, y: 1.0, angle },
                ..Pin::default()
            };
            assert_eq!(pin.root_in_library(), expected);
        }
    }

    #[test]
    fn old_symbol_and_pin_json_use_kicad_defaults() {
        let symbol: Symbol = serde_json::from_str(
            r#"{
                "id":"00000000-0000-0000-0000-000000000001",
                "name":"Device:R",
                "library":"Device",
                "pins":[{
                    "id":"00000000-0000-0000-0000-000000000002",
                    "number":"1",
                    "name":"~",
                    "electrical_type":"Passive",
                    "position":{"x":0,"y":3.81,"angle":270},
                    "direction":"Unspecified"
                }]
            }"#,
        )
        .expect("old symbol JSON loads");

        assert!(symbol.graphics.is_empty());
        assert!(symbol.pin_names_visible);
        assert!(symbol.pin_numbers_visible);
        assert_eq!(symbol.pin_name_offset, DEFAULT_PIN_NAME_OFFSET);
        let pin = &symbol.pins[0];
        assert_eq!(pin.length, 2.54);
        assert_eq!(pin.unit, 1);
        assert_eq!(pin.body_style, 1);
        assert_eq!(pin.graphic, PinGraphic::Line);
        assert!(pin.visible);
        assert_eq!(pin.source_ordinal, 0);
    }
}
