//! Component definitions and library management.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Pin, Point};

const fn default_body_style() -> u32 {
    1
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Component {
    pub id: Uuid,
    pub reference_designator: String,
    pub symbol_id: Uuid,
    pub footprint_id: Uuid,
    pub properties: Vec<ComponentProperty>,
    /// Schematic placement of this component.
    #[serde(default)]
    pub placement: ComponentPlacement,
    /// Library identifier from a source file, for example `Device:R`.
    #[serde(default)]
    pub library_id: String,
    /// Embedded-cache symbol name. An empty value uses [`Component::library_id`].
    #[serde(default)]
    pub lib_name: String,
    /// Placed pin identity and alternate-function selections from the source.
    #[serde(default)]
    pub pins: Vec<ComponentPin>,
    /// Absolute positions of imported component properties.
    ///
    /// The complete property S-expressions remain in `preserved`; this typed
    /// placement data lets an editor move fields without discarding their
    /// effects, UUIDs or unknown children.
    #[serde(default)]
    pub property_placements: Vec<ComponentPropertyPlacement>,
    /// Source constructs with no KaiCad model field, retained for export.
    #[serde(default)]
    pub preserved: Vec<crate::PreservedNode>,
}

impl Component {
    /// Name used to resolve this component in the schematic's embedded cache.
    pub fn cache_lib_id(&self) -> &str {
        if self.lib_name.is_empty() { &self.library_id } else { &self.lib_name }
    }

    /// Translate all typed property placements by `delta` in schematic millimetres.
    ///
    /// The operation is atomic: a non-finite delta or result leaves every
    /// placement unchanged and returns `false`. Component placement itself is
    /// deliberately not changed; callers can stage both changes in one
    /// undoable candidate.
    pub fn translate_property_placements(&mut self, delta: Point) -> bool {
        if !delta.x.is_finite()
            || !delta.y.is_finite()
            || self.property_placements.iter().any(|property| {
                !property.position.x.is_finite()
                    || !property.position.y.is_finite()
                    || !(property.position.x + delta.x).is_finite()
                    || !(property.position.y + delta.y).is_finite()
            })
        {
            return false;
        }

        for property in &mut self.property_placements {
            property.position.x += delta.x;
            property.position.y += delta.y;
        }
        true
    }
}

/// A placed pin's source identity and selected alternate function.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentPin {
    pub number: String,
    #[serde(default)]
    pub uuid: Option<Uuid>,
    /// Alternate pin-function name; empty selects the base function.
    #[serde(default)]
    pub alternate: String,
}

/// Default component field text height in schematic millimetres.
pub const DEFAULT_PROPERTY_FONT_SIZE: f64 = 1.27;

fn default_property_font_size() -> f64 {
    DEFAULT_PROPERTY_FONT_SIZE
}

/// Absolute position, rotation and text style of a named component property.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComponentPropertyPlacement {
    /// Property name, matched to the corresponding preserved source occurrence.
    pub name: String,
    /// Absolute field position in schematic millimetres.
    pub position: Point,
    /// Field rotation in degrees.
    pub rotation: f64,
    /// Field text height in schematic millimetres.
    #[serde(default = "default_property_font_size")]
    pub font_size: f64,
    /// Whether the field text is left-justified at its position.
    #[serde(default)]
    pub justify_left: bool,
    /// Whether the field text is right-justified at its position.
    #[serde(default)]
    pub justify_right: bool,
    /// Whether the field text is top-justified at its position.
    #[serde(default)]
    pub justify_top: bool,
    /// Whether the field text is bottom-justified at its position.
    #[serde(default)]
    pub justify_bottom: bool,
}

impl Default for ComponentPropertyPlacement {
    fn default() -> Self {
        Self {
            name: String::new(),
            position: Point::default(),
            rotation: 0.0,
            font_size: DEFAULT_PROPERTY_FONT_SIZE,
            justify_left: false,
            justify_right: false,
            justify_top: false,
            justify_bottom: false,
        }
    }
}

/// Position, rotation, unit and body style of a placed schematic component.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ComponentPlacement {
    /// Placement origin in schematic millimetres.
    pub position: Point,
    /// Rotation in degrees, counter-clockwise.
    pub rotation: f64,
    /// Symbol unit number; zero means unspecified.
    pub unit: u32,
    /// Symbol body style (the legacy KiCad name is `convert`).
    #[serde(default = "default_body_style")]
    pub body_style: u32,
    #[serde(default)]
    pub mirror: Option<ComponentMirror>,
}

impl Default for ComponentPlacement {
    fn default() -> Self {
        Self { position: Point::default(), rotation: 0.0, unit: 0, body_style: 1, mirror: None }
    }
}

impl ComponentPlacement {
    /// Transform a raw KiCad library point into schematic millimetres.
    ///
    /// This matches KiCad's symbol transform: first negate library Y, then
    /// apply the cardinal rotation and optional mirror matrix, then translate
    /// to the component origin. Non-cardinal rotations return `None`.
    pub fn transform_library_point(&self, point: Point) -> Option<Point> {
        let mut transform = PlacementTransform::rotation(self.rotation)?;
        if let Some(mirror) = self.mirror {
            // SCH_SYMBOL::SetOrientation composes old_transform * mirror.
            transform = transform.multiply(PlacementTransform::mirror(mirror));
        }
        let local = transform.apply(Point::new(point.x, -point.y));
        Some(Point::new(self.position.x + local.x, self.position.y + local.y))
    }

    /// Transform a library pin's electrical connection point.
    pub fn pin_connection(&self, pin: &Pin) -> Option<Point> {
        self.transform_library_point(Point::new(pin.position.x, pin.position.y))
    }

    /// Transform a library pin's body-side root point.
    pub fn pin_root(&self, pin: &Pin) -> Option<Point> {
        self.transform_library_point(pin.root_in_library())
    }
}

/// KiCad's placed-symbol mirror axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ComponentMirror {
    X,
    Y,
}

#[derive(Debug, Clone, Copy)]
struct PlacementTransform {
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
}

impl PlacementTransform {
    fn rotation(rotation: f64) -> Option<Self> {
        let (x1, y1, x2, y2) = match rotation {
            0.0 => (1.0, 0.0, 0.0, 1.0),
            90.0 => (0.0, 1.0, -1.0, 0.0),
            180.0 => (-1.0, 0.0, 0.0, -1.0),
            270.0 => (0.0, -1.0, 1.0, 0.0),
            _ => return None,
        };
        Some(Self { x1, y1, x2, y2 })
    }

    const fn mirror(mirror: ComponentMirror) -> Self {
        let (x1, y2) = match mirror {
            ComponentMirror::X => (1.0, -1.0),
            ComponentMirror::Y => (-1.0, 1.0),
        };
        Self { x1, y1: 0.0, x2: 0.0, y2 }
    }

    const fn multiply(self, rhs: Self) -> Self {
        Self {
            x1: self.x1 * rhs.x1 + self.y1 * rhs.x2,
            y1: self.x1 * rhs.y1 + self.y1 * rhs.y2,
            x2: self.x2 * rhs.x1 + self.y2 * rhs.x2,
            y2: self.x2 * rhs.y1 + self.y2 * rhs.y2,
        }
    }

    fn apply(self, point: Point) -> Point {
        Point::new(self.x1 * point.x + self.y1 * point.y, self.x2 * point.x + self.y2 * point.y)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComponentProperty {
    pub name: String,
    pub value: String,
}

#[cfg(test)]
mod tests {
    use super::{Component, ComponentMirror, ComponentPlacement, ComponentPropertyPlacement};
    use crate::{Pin, PinPosition, Point};

    #[test]
    fn property_placements_translate_atomically() {
        let mut component = Component {
            property_placements: vec![
                ComponentPropertyPlacement {
                    name: "Reference".to_string(),
                    position: Point::new(10.0, 20.0),
                    rotation: 90.0,
                    ..Default::default()
                },
                ComponentPropertyPlacement {
                    name: "Value".to_string(),
                    position: Point::new(11.0, 18.0),
                    rotation: 0.0,
                    ..Default::default()
                },
            ],
            ..Component::default()
        };

        assert!(component.translate_property_placements(Point::new(1.25, -2.0)));
        assert_eq!(component.property_placements[0].position, Point::new(11.25, 18.0));
        assert_eq!(component.property_placements[1].position, Point::new(12.25, 16.0));
        assert_eq!(component.property_placements[0].rotation, 90.0);

        let before = component.property_placements.clone();
        assert!(!component.translate_property_placements(Point::new(f64::NAN, 1.0)));
        assert_eq!(component.property_placements, before);
        component.property_placements[0].position.x = f64::MAX;
        let before = component.property_placements.clone();
        assert!(!component.translate_property_placements(Point::new(f64::MAX, 0.0)));
        assert_eq!(component.property_placements, before);
    }

    #[test]
    fn old_component_json_defaults_new_placement_and_cache_fields() {
        let json = r#"{
            "id":"00000000-0000-0000-0000-000000000001",
            "reference_designator":"R1",
            "symbol_id":"00000000-0000-0000-0000-000000000002",
            "footprint_id":"00000000-0000-0000-0000-000000000000",
            "properties":[{"name":"Value","value":"10k"}]
        }"#;
        let component: Component = serde_json::from_str(json).expect("old component JSON loads");
        assert!(component.property_placements.is_empty());
        assert_eq!(component.properties[0].value, "10k");
        assert_eq!(component.placement.body_style, 1);
        assert_eq!(component.placement.mirror, None);
        assert!(component.lib_name.is_empty());
        assert!(component.pins.is_empty());
        assert_eq!(component.cache_lib_id(), "");
    }

    #[test]
    fn placement_matches_kicad_rotation_and_mirror_matrices() {
        let pin = Pin {
            length: 1.0,
            position: PinPosition { x: 2.0, y: 1.0, angle: 0.0 },
            ..Pin::default()
        };
        let cases = [
            (0.0, None, Point::new(102.0, 49.0), Point::new(103.0, 49.0)),
            (90.0, None, Point::new(99.0, 48.0), Point::new(99.0, 47.0)),
            (180.0, None, Point::new(98.0, 51.0), Point::new(97.0, 51.0)),
            (270.0, None, Point::new(101.0, 52.0), Point::new(101.0, 53.0)),
            (90.0, Some(ComponentMirror::X), Point::new(101.0, 48.0), Point::new(101.0, 47.0)),
            (90.0, Some(ComponentMirror::Y), Point::new(99.0, 52.0), Point::new(99.0, 53.0)),
        ];

        for (rotation, mirror, connection, root) in cases {
            let placement = ComponentPlacement {
                position: Point::new(100.0, 50.0),
                rotation,
                mirror,
                ..ComponentPlacement::default()
            };
            assert_eq!(placement.pin_connection(&pin), Some(connection));
            assert_eq!(placement.pin_root(&pin), Some(root));
        }
    }

    #[test]
    fn non_cardinal_placement_rotation_is_unsupported() {
        let placement = ComponentPlacement { rotation: 45.0, ..ComponentPlacement::default() };
        assert_eq!(placement.transform_library_point(Point::new(1.0, 2.0)), None);
    }
}
