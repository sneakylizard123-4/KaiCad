//! Component definitions and library management.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Point;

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

/// Absolute position and rotation of a named component property.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ComponentPropertyPlacement {
    /// Property name, matched to the corresponding preserved source occurrence.
    pub name: String,
    /// Absolute field position in schematic millimetres.
    pub position: Point,
    /// Field rotation in degrees.
    pub rotation: f64,
}

/// Position, rotation and unit of a placed schematic component.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ComponentPlacement {
    /// Placement origin in schematic millimetres.
    pub position: Point,
    /// Rotation in degrees, counter-clockwise.
    pub rotation: f64,
    /// Symbol unit number; zero means unspecified.
    pub unit: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComponentProperty {
    pub name: String,
    pub value: String,
}

#[cfg(test)]
mod tests {
    use super::{Component, ComponentPropertyPlacement};
    use crate::Point;

    #[test]
    fn property_placements_translate_atomically() {
        let mut component = Component {
            property_placements: vec![
                ComponentPropertyPlacement {
                    name: "Reference".to_string(),
                    position: Point::new(10.0, 20.0),
                    rotation: 90.0,
                },
                ComponentPropertyPlacement {
                    name: "Value".to_string(),
                    position: Point::new(11.0, 18.0),
                    rotation: 0.0,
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
    fn old_component_json_defaults_property_placements() {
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
    }
}
