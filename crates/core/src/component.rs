//! Component definitions and library management.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Pin, Point};

const fn default_body_style() -> u32 {
    1
}

/// One reference record from a symbol's `(instances ...)` node.
///
/// KiCad stores one reference for every hierarchical instance path. A child
/// sheet file used more than once has one record per use.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolInstanceReference {
    /// Project name stored in the source node; may be empty.
    #[serde(default)]
    pub project: String,
    /// Hierarchical sheet path such as `/root-uuid/sheet-uuid`.
    pub path: String,
    /// Reference designator used for this instance path.
    pub reference: String,
    /// Unit stored for this instance path, when present.
    #[serde(default)]
    pub unit: Option<u32>,
    /// Unmodelled children such as variants, retained for export.
    #[serde(default)]
    pub preserved: Vec<crate::PreservedNode>,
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
    /// Per-instance reference table from the `(instances ...)` node.
    #[serde(default)]
    pub instance_references: Vec<SymbolInstanceReference>,
}

impl Component {
    /// Reference recorded for one sheet instance path.
    pub fn instance_reference(&self, path: &str) -> Option<&str> {
        self.instance_references
            .iter()
            .find(|entry| entry.path == path)
            .map(|entry| entry.reference.as_str())
    }

    /// Set the reference recorded for one sheet instance path.
    ///
    /// Adds an entry when the table exists but has no record for `path`.
    /// Returns `true` when the entry changed.
    pub fn set_instance_reference(&mut self, path: &str, reference: &str) -> bool {
        if let Some(entry) = self.instance_references.iter_mut().find(|entry| entry.path == path) {
            if entry.reference == reference {
                return false;
            }
            entry.reference = reference.to_string();
            return true;
        }
        let project =
            self.instance_references.first().map(|entry| entry.project.clone()).unwrap_or_default();
        self.instance_references.push(SymbolInstanceReference {
            project,
            path: path.to_string(),
            reference: reference.to_string(),
            unit: Some(self.placement.unit.max(1)),
            preserved: Vec::new(),
        });
        true
    }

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

    /// Rotate the component 90 degrees counter-clockwise.
    ///
    /// The placement rotation and all typed property positions/rotations move
    /// together. Non-cardinal rotations and non-finite property values leave
    /// the component unchanged and return `false`.
    pub fn rotate_ccw(&mut self) -> bool {
        self.rotate_quarter(90.0)
    }

    /// Rotate the component 90 degrees clockwise.
    pub fn rotate_cw(&mut self) -> bool {
        self.rotate_quarter(270.0)
    }

    fn rotate_quarter(&mut self, degrees: f64) -> bool {
        let current = self.placement.rotation;
        if !matches!(current, 0.0 | 90.0 | 180.0 | 270.0) {
            return false;
        }
        let origin = self.placement.position;
        if !origin.x.is_finite() || !origin.y.is_finite() {
            return false;
        }
        let Some(positions) = self.rotated_property_positions(origin, degrees) else {
            return false;
        };
        for (property, position) in self.property_placements.iter_mut().zip(positions) {
            property.position = position;
            property.rotation = (property.rotation + degrees).rem_euclid(360.0);
        }
        self.placement.rotation = (current + degrees).rem_euclid(360.0);
        true
    }

    fn rotated_property_positions(&self, origin: Point, degrees: f64) -> Option<Vec<Point>> {
        let mut positions = Vec::with_capacity(self.property_placements.len());
        for property in &self.property_placements {
            let position = property.position;
            if !position.x.is_finite() || !position.y.is_finite() || !property.rotation.is_finite()
            {
                return None;
            }
            let dx = position.x - origin.x;
            let dy = position.y - origin.y;
            let (nx, ny) = match degrees as i32 {
                90 => (dy, -dx),
                180 => (-dx, -dy),
                270 => (-dy, dx),
                _ => (dx, dy),
            };
            let next = Point::new(origin.x + nx, origin.y + ny);
            if !next.x.is_finite() || !next.y.is_finite() {
                return None;
            }
            positions.push(next);
        }
        Some(positions)
    }

    /// Mirror the component across an axis through its placement position.
    ///
    /// `ComponentMirror::X` flips top to bottom; `ComponentMirror::Y` flips
    /// left to right. Typed property positions mirror with the body; the
    /// operation is atomic and returns `false` for unsupported placements or
    /// non-finite values.
    pub fn mirror_in_place(&mut self, axis: ComponentMirror) -> bool {
        let origin = self.placement.position;
        if !origin.x.is_finite() || !origin.y.is_finite() {
            return false;
        }
        let mut placement = self.placement;
        if !placement.mirror_in_place(axis) {
            return false;
        }
        let mut positions = Vec::with_capacity(self.property_placements.len());
        for property in &self.property_placements {
            let position = property.position;
            if !position.x.is_finite() || !position.y.is_finite() {
                return false;
            }
            let next = match axis {
                ComponentMirror::X => Point::new(position.x, origin.y - (position.y - origin.y)),
                ComponentMirror::Y => Point::new(origin.x - (position.x - origin.x), position.y),
            };
            if !next.x.is_finite() || !next.y.is_finite() {
                return false;
            }
            positions.push(next);
        }
        self.placement = placement;
        for (property, position) in self.property_placements.iter_mut().zip(positions) {
            property.position = position;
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
    /// Whether the field text is visible on the schematic.
    #[serde(default = "default_property_visible")]
    pub visible: bool,
    /// Whether the field name is shown before the value.
    #[serde(default)]
    pub show_name: bool,
    /// Whether the field text uses an italic style.
    #[serde(default)]
    pub italic: bool,
    /// Whether the field text uses a bold style.
    #[serde(default)]
    pub bold: bool,
}

const fn default_property_visible() -> bool {
    true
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
            visible: true,
            show_name: false,
            italic: false,
            bold: false,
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
    fn linear_transform(&self) -> Option<PlacementTransform> {
        let mut transform = PlacementTransform::rotation(self.rotation)?;
        if let Some(mirror) = self.mirror {
            transform = transform.multiply(PlacementTransform::mirror(mirror));
        }
        Some(transform)
    }

    fn from_linear_transform(
        transform: PlacementTransform,
    ) -> Option<(f64, Option<ComponentMirror>)> {
        for rotation in [0.0, 90.0, 180.0, 270.0] {
            let base = PlacementTransform::rotation(rotation)?;
            if base.same(transform) {
                return Some((rotation, None));
            }
            for mirror in [ComponentMirror::X, ComponentMirror::Y] {
                if base.multiply(PlacementTransform::mirror(mirror)).same(transform) {
                    return Some((rotation, Some(mirror)));
                }
            }
        }
        None
    }

    /// Apply a reflection across a schematic-space axis to this placement.
    ///
    /// The result is folded back into the supported rotation and single-mirror
    /// representation. Unsupported rotations return `false` unchanged.
    pub fn mirror_in_place(&mut self, axis: ComponentMirror) -> bool {
        let Some(current) = self.linear_transform() else {
            return false;
        };
        let reflected = PlacementTransform::mirror(axis).multiply(current);
        let Some((rotation, mirror)) = Self::from_linear_transform(reflected) else {
            return false;
        };
        self.rotation = rotation;
        self.mirror = mirror;
        true
    }

    /// Transform a raw KiCad library point into schematic millimetres.
    ///
    /// This matches KiCad's symbol transform: first negate library Y, then
    /// apply the cardinal rotation and optional mirror matrix, then translate
    /// to the component origin. Non-cardinal rotations return `None`.
    pub fn transform_library_point(&self, point: Point) -> Option<Point> {
        let transform = self.linear_transform()?;
        let local = transform.apply(Point::new(point.x, -point.y));
        Some(Point::new(self.position.x + local.x, self.position.y + local.y))
    }

    /// Apply this placement's rotation and mirror to a schematic-space direction.
    pub fn transform_vector(&self, vector: Point) -> Option<Point> {
        self.linear_transform().map(|transform| transform.apply(vector))
    }

    /// Whether the symbol transform swaps horizontal and vertical field text.
    pub fn swaps_field_orientation(&self) -> bool {
        self.linear_transform().is_some_and(|transform| transform.y1 != 0.0)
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

    fn same(self, other: Self) -> bool {
        (self.x1 - other.x1).abs() < 1e-9
            && (self.y1 - other.y1).abs() < 1e-9
            && (self.x2 - other.x2).abs() < 1e-9
            && (self.y2 - other.y2).abs() < 1e-9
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
    fn placement_transforms_vectors_and_reports_field_orientation_swaps() {
        let cases = [
            (0.0, None, false, Point::new(1.0, 0.0), Point::new(0.0, 1.0)),
            (90.0, None, true, Point::new(0.0, -1.0), Point::new(1.0, 0.0)),
            (180.0, None, false, Point::new(-1.0, 0.0), Point::new(0.0, -1.0)),
            (270.0, None, true, Point::new(0.0, 1.0), Point::new(-1.0, 0.0)),
            (0.0, Some(ComponentMirror::X), false, Point::new(1.0, 0.0), Point::new(0.0, -1.0)),
            (0.0, Some(ComponentMirror::Y), false, Point::new(-1.0, 0.0), Point::new(0.0, 1.0)),
            (90.0, Some(ComponentMirror::X), true, Point::new(0.0, -1.0), Point::new(-1.0, 0.0)),
            (90.0, Some(ComponentMirror::Y), true, Point::new(0.0, 1.0), Point::new(1.0, 0.0)),
        ];

        for (rotation, mirror, swaps, horizontal, vertical) in cases {
            let placement =
                ComponentPlacement { rotation, mirror, ..ComponentPlacement::default() };
            assert_eq!(placement.swaps_field_orientation(), swaps, "{rotation} {mirror:?}");
            assert_eq!(
                placement.transform_vector(Point::new(1.0, 0.0)),
                Some(horizontal),
                "{rotation} {mirror:?}"
            );
            assert_eq!(
                placement.transform_vector(Point::new(0.0, 1.0)),
                Some(vertical),
                "{rotation} {mirror:?}"
            );
        }

        let unsupported = ComponentPlacement { rotation: 45.0, ..ComponentPlacement::default() };
        assert_eq!(unsupported.transform_vector(Point::new(1.0, 0.0)), None);
        assert!(!unsupported.swaps_field_orientation());
    }

    #[test]
    fn non_cardinal_placement_rotation_is_unsupported() {
        let placement = ComponentPlacement { rotation: 45.0, ..ComponentPlacement::default() };
        assert_eq!(placement.transform_library_point(Point::new(1.0, 2.0)), None);
    }

    #[test]
    fn rotation_and_mirror_move_property_placements_with_the_body() {
        let mut component = Component {
            placement: ComponentPlacement {
                position: Point::new(10.0, 20.0),
                rotation: 0.0,
                ..Default::default()
            },
            property_placements: vec![
                ComponentPropertyPlacement {
                    name: "Reference".to_string(),
                    position: Point::new(12.0, 19.0),
                    rotation: 0.0,
                    ..Default::default()
                },
                ComponentPropertyPlacement {
                    name: "Value".to_string(),
                    position: Point::new(12.0, 21.0),
                    rotation: 90.0,
                    ..Default::default()
                },
            ],
            ..Component::default()
        };
        let before_point =
            component.placement.transform_library_point(Point::new(2.0, 1.0)).expect("cardinal");

        assert!(component.rotate_ccw());
        assert_eq!(component.placement.rotation, 90.0);
        assert_eq!(component.property_placements[0].position, Point::new(9.0, 18.0));
        assert_eq!(component.property_placements[0].rotation, 90.0);
        assert_eq!(component.property_placements[1].position, Point::new(11.0, 18.0));
        assert_eq!(component.property_placements[1].rotation, 180.0);
        let rotated_point =
            component.placement.transform_library_point(Point::new(2.0, 1.0)).expect("cardinal");
        assert_ne!(before_point, rotated_point);

        assert!(component.rotate_cw());
        assert_eq!(component.placement.rotation, 0.0);
        assert_eq!(component.property_placements[0].position, Point::new(12.0, 19.0));
        assert_eq!(component.property_placements[0].rotation, 0.0);

        assert!(component.mirror_in_place(ComponentMirror::Y));
        assert_eq!(component.property_placements[0].position, Point::new(8.0, 19.0));
        assert_eq!(component.property_placements[1].position, Point::new(8.0, 21.0));
        let mirrored_point =
            component.placement.transform_library_point(Point::new(2.0, 1.0)).expect("cardinal");
        assert_eq!(
            mirrored_point,
            Point::new(20.0 - before_point.x, before_point.y),
            "horizontal mirror reflects the rendered geometry"
        );
        assert!(component.mirror_in_place(ComponentMirror::X));
        assert_eq!(component.property_placements[0].position, Point::new(8.0, 21.0));
        let double_mirrored =
            component.placement.transform_library_point(Point::new(2.0, 1.0)).expect("cardinal");
        assert_eq!(double_mirrored, Point::new(20.0 - before_point.x, 40.0 - before_point.y));

        let original = component.clone();
        component.placement.rotation = 45.0;
        let before = component.property_placements.clone();
        assert!(!component.rotate_ccw());
        assert_eq!(component.placement.rotation, 45.0);
        assert_eq!(component.property_placements, before);
        let _ = original;
    }
}
