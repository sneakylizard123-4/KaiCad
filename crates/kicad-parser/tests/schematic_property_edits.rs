use core::component::{Component, ComponentProperty};
use core::sheet::Wire;
use core::{Point, PreservedNode};
use kicad_parser::{parse_schematic, write_schematic};

const FIXTURE: &str = r#"(kicad_sch (version 20231120) (generator "eeschema") (generator_version "8.0")
  (uuid "11111111-1111-1111-1111-111111111111")
  (paper "A4")
  (lib_symbols
    (symbol "Device:R"
      (property "Reference" "R" (at 2.032 0 90) (effects (font (size 1.27 1.27))))
      (property "Value" "R" (at 0 0 90) (effects (font (size 1.27 1.27))))
      (property "Footprint" "" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
      (symbol "R_0_1"
        (rectangle (start -1.016 -2.54) (end 1.016 2.54)
          (stroke (width 0.254) (type default)) (fill (type none))))))
  (symbol (lib_id "Device:R") (at 50 50 0) (unit 1)
    (exclude_from_sim no) (in_bom yes) (on_board yes)
    (uuid "88888888-8888-8888-8888-888888888888")
    (property "Reference" "R1" (at 52.07 48.26 0)
      (effects (font (size 1.27 1.27)) (justify left))
      (uuid "12345678-1234-1234-1234-123456789001"))
    (property "Value" "10k" (at 52.07 50.8 0)
      (effects (font (size 1.27 1.27)) (justify left))
      (future_value "keep \"this\"" (nested 1 2)))
    (property "Footprint" "Resistor_SMD:R_0603_1608Metric" (at 50 50 0)
      (effects (font (size 1.27 1.27)) hide))
    (property "Datasheet" "~" (at 50 50 0)
      (effects (font (size 1.27 1.27)) hide))
    (property "Custom" "untouched" (at 51 49 0)
      (effects (font (size 1.27 1.27)) hide)
      (future_custom (enabled yes)))
    (pin "1" (uuid "99999999-9999-9999-9999-999999999999"))
    (pin "2" (uuid "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"))
    (instances (project "property-edit"
      (path "/11111111-1111-1111-1111-111111111111" (reference "R1") (unit 1)))))
  (text "unrelated retained text" (at 20 20 0)
    (effects (font (size 1.27 1.27)))
    (uuid "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb"))
  (sheet_instances (path "/" (page "1")))
)"#;

fn property<'a>(component: &'a Component, name: &str) -> &'a ComponentProperty {
    component
        .properties
        .iter()
        .find(|property| property.name == name)
        .unwrap_or_else(|| panic!("missing semantic property {name}"))
}

fn property_mut<'a>(component: &'a mut Component, name: &str) -> &'a mut ComponentProperty {
    component
        .properties
        .iter_mut()
        .find(|property| property.name == name)
        .unwrap_or_else(|| panic!("missing semantic property {name}"))
}

fn preserved_property<'a>(component: &'a Component, name: &str) -> &'a PreservedNode {
    let prefix = format!("(property \"{name}\" ");
    component
        .preserved
        .iter()
        .find(|node| node.head == "property" && node.source.starts_with(&prefix))
        .unwrap_or_else(|| panic!("missing preserved property {name}"))
}

fn source_from_at(source: &str) -> &str {
    let index = source.find(" (at ").expect("property has an at node");
    &source[index + 1..]
}

fn root_source(data: &core::SchematicData, head: &str) -> String {
    data.source
        .as_ref()
        .expect("source document")
        .preserved
        .iter()
        .find(|node| node.head == head)
        .unwrap_or_else(|| panic!("missing root source {head}"))
        .source
        .clone()
}

#[test]
fn semantic_value_and_footprint_edits_merge_with_preserved_properties() {
    let imported = parse_schematic(FIXTURE).expect("fixture imports");
    // lib_symbols are now parsed into typed symbols for rendering; preserved source is still kept.
    assert!(!imported.data.symbols.is_empty());
    assert!(imported.data.nets.is_empty());

    let original_order: Vec<String> = imported.data.components[0]
        .properties
        .iter()
        .map(|property| property.name.clone())
        .collect();
    let reference_source =
        preserved_property(&imported.data.components[0], "Reference").source.clone();
    let datasheet_source =
        preserved_property(&imported.data.components[0], "Datasheet").source.clone();
    let custom_source = preserved_property(&imported.data.components[0], "Custom").source.clone();
    let value_suffix =
        source_from_at(&preserved_property(&imported.data.components[0], "Value").source)
            .to_string();
    let footprint_suffix =
        source_from_at(&preserved_property(&imported.data.components[0], "Footprint").source)
            .to_string();
    let library_source = root_source(&imported.data, "lib_symbols");
    assert!(imported.data.sheets[0].graphics.iter().any(|graphic| {
        matches!(graphic, core::sheet::SheetGraphic::Text { text, .. } if text == "unrelated retained text")
    }));
    let instances_source = imported.data.components[0]
        .preserved
        .iter()
        .find(|node| node.head == "instances")
        .expect("instances")
        .source
        .clone();

    let edited_value = "  22 kΩ \"rated\" \\ path\nnext\tend  ";
    let edited_footprint = "Resistor_ThroughHole:R_Axial DIN0207 horizontal";
    let mut edited = imported.data.clone();
    property_mut(&mut edited.components[0], "Value").value = edited_value.to_string();
    property_mut(&mut edited.components[0], "Footprint").value = edited_footprint.to_string();

    let document = write_schematic(&edited).expect("edited schematic exports");
    assert!(document.contains(&reference_source));
    assert!(document.contains(&datasheet_source));
    assert!(document.contains(&custom_source));
    assert!(document.contains(&library_source));
    assert!(document.contains(
        "(text \"unrelated retained text\" (at 20 20 0) (effects (font (size 1.27 1.27))) (uuid \"bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb\"))"
    ));
    assert!(document.contains(&instances_source));
    assert!(document.contains("(future_value \"keep \\\"this\\\"\" (nested 1 2))"));

    // One occurrence belongs to lib_symbols and one to the placed component.
    for name in ["Reference", "Value", "Footprint"] {
        assert_eq!(document.matches(&format!("(property \"{name}\" ")).count(), 2, "{name}");
    }

    let reopened = parse_schematic(&document).expect("edited schematic reimports");
    let component = &reopened.data.components[0];
    assert_eq!(property(component, "Value").value, edited_value);
    assert_eq!(property(component, "Footprint").value, edited_footprint);
    assert_eq!(property(component, "Reference").value, "R1");
    assert_eq!(property(component, "Custom").value, "untouched");
    assert_eq!(
        component.properties.iter().map(|property| property.name.clone()).collect::<Vec<_>>(),
        original_order
    );
    for name in ["Reference", "Value", "Footprint"] {
        assert_eq!(component.properties.iter().filter(|property| property.name == name).count(), 1);
    }
    assert!(preserved_property(component, "Value").source.ends_with(&value_suffix));
    assert!(preserved_property(component, "Footprint").source.ends_with(&footprint_suffix));
    assert_eq!(preserved_property(component, "Reference").source, reference_source);
    assert_eq!(component.property_placements[0].position, Point::new(52.07, 48.26));
    assert_eq!(component.property_placements[0].rotation, 0.0);
    assert_eq!(component.property_placements[0].font_size, 1.27);
    assert!(component.property_placements[0].justify_left);
    assert!(!component.property_placements[0].justify_right);
    assert!(!component.property_placements[0].justify_top);
    assert!(!component.property_placements[0].justify_bottom);
    assert!(!reopened.data.symbols.is_empty());
    assert!(reopened.data.nets.is_empty());

    let second = write_schematic(&reopened.data).expect("stable export");
    assert_eq!(second, document);
}

#[test]
fn property_translation_updates_only_absolute_at_coordinates() {
    let imported = parse_schematic(FIXTURE).expect("fixture imports");
    let mut edited = imported.data.clone();
    let reference = preserved_property(&edited.components[0], "Reference").source.clone();

    assert!(edited.components[0].translate_property_placements(Point::new(1.25, -2.0)));
    edited.components[0].placement.position.x += 1.25;
    edited.components[0].placement.position.y -= 2.0;

    let document = write_schematic(&edited).expect("translated schematic exports");
    assert!(document.contains("(future_value \"keep \\\"this\\\"\" (nested 1 2))"));
    assert!(document.contains("(uuid \"12345678-1234-1234-1234-123456789001\")"));

    let reopened = parse_schematic(&document).expect("translated schematic reimports");
    let component = &reopened.data.components[0];
    assert_eq!(component.placement.position, Point::new(51.25, 48.0));
    assert_eq!(component.property_placements[0].position, Point::new(53.32, 46.26));
    assert_eq!(component.property_placements[0].rotation, 0.0);
    assert_eq!(component.property_placements[1].position, Point::new(53.32, 48.8));
    assert_eq!(component.property_placements[2].position, Point::new(51.25, 48.0));
    assert!(preserved_property(component, "Value").source.contains("(future_value"));
    assert_ne!(preserved_property(component, "Reference").source, reference);
}

#[test]
fn semantic_merge_also_supports_legacy_components_without_placement_metadata() {
    let imported = parse_schematic(FIXTURE).expect("fixture imports");
    let footprint_suffix =
        source_from_at(&preserved_property(&imported.data.components[0], "Footprint").source)
            .to_string();
    let mut edited = imported.data.clone();
    edited.components[0].property_placements.clear();
    property_mut(&mut edited.components[0], "Footprint").value =
        "Library:New Footprint".to_string();

    let document = write_schematic(&edited).expect("legacy component exports");
    let reopened = parse_schematic(&document).expect("legacy component reimports");
    let component = &reopened.data.components[0];
    assert_eq!(property(component, "Footprint").value, "Library:New Footprint");
    assert!(preserved_property(component, "Footprint").source.ends_with(&footprint_suffix));
    assert_eq!(
        component.properties.iter().filter(|property| property.name == "Footprint").count(),
        1
    );
}

#[test]
fn removed_property_is_dropped_and_generated_property_keeps_its_placement() {
    let imported = parse_schematic(FIXTURE).expect("fixture imports");
    let mut data = imported.data;
    data.components[0].properties.retain(|property| property.name != "Datasheet");
    data.components[0].property_placements.retain(|placement| placement.name != "Datasheet");
    data.components[0]
        .properties
        .push(ComponentProperty { name: "MPN".to_string(), value: "ABC \"123\"".to_string() });
    data.components[0].property_placements.push(core::component::ComponentPropertyPlacement {
        name: "MPN".to_string(),
        position: Point::new(55.0, 52.0),
        rotation: 90.0,
        font_size: 1.5,
        justify_left: true,
        ..Default::default()
    });

    let document = write_schematic(&data).expect("edited schematic exports");
    assert_eq!(
        document.matches("(property \"Datasheet\" ").count(),
        0,
        "the removed component property is not written"
    );
    assert!(document.contains("(property \"MPN\" \"ABC \\\"123\\\"\" (at 55 52 90)"));
    assert!(document.contains("(effects (font (size 1.5 1.5)) (justify left))"));
    let reopened = parse_schematic(&document).expect("edited schematic reimports");
    let component = &reopened.data.components[0];
    assert_eq!(property(component, "MPN").value, "ABC \"123\"");
    assert!(!component.properties.iter().any(|property| property.name == "Datasheet"));
    let placement = component
        .property_placements
        .iter()
        .find(|placement| placement.name == "MPN")
        .expect("generated placement round-trips");
    assert_eq!(placement.position, Point::new(55.0, 52.0));
    assert_eq!(placement.rotation, 90.0);
    assert_eq!(placement.font_size, 1.5);
    assert!(placement.justify_left);
    assert_eq!(write_schematic(&reopened.data).expect("stable export"), document);
}

#[test]
fn export_uses_typed_object_uuids_for_wires_and_components() {
    let imported = parse_schematic(FIXTURE).expect("fixture imports");
    let mut data = imported.data;
    let old_wire = uuid::Uuid::from_u128(0xcccc_cccc_cccc_cccc_cccc_cccc_cccc_cccc);
    let new_wire = uuid::Uuid::from_u128(0xdddd_dddd_dddd_dddd_dddd_dddd_dddd_dddd);
    data.sheets[0].wires.push(Wire {
        id: old_wire,
        points: vec![Point::new(10.0, 10.0), Point::new(20.0, 10.0)],
        preserved: vec![PreservedNode {
            head: "uuid".to_string(),
            source: format!("(uuid \"{old_wire}\")"),
        }],
    });
    data.sheets[0].wires[0].id = new_wire;
    let old_component = data.components[0].id;
    let new_component = uuid::Uuid::from_u128(0xeeee_eeee_eeee_eeee_eeee_eeee_eeee_eeee);
    data.components[0].id = new_component;

    let document = write_schematic(&data).expect("edited schematic exports");
    assert!(document.contains(&new_wire.to_string()));
    assert!(!document.contains(&old_wire.to_string()));
    assert!(document.contains(&new_component.to_string()));
    assert!(!document.contains(&old_component.to_string()));
    let reopened = parse_schematic(&document).expect("edited schematic reimports");
    assert_eq!(reopened.data.sheets[0].wires[0].id, new_wire);
    assert_eq!(reopened.data.components[0].id, new_component);
}
