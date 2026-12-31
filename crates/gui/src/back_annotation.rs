//! Back annotation: update the schematic from board footprint changes.
//!
//! KiCad's Tools > Update Schematic from PCB copies board changes back into
//! the schematic. This bounded port transfers:
//!
//! - the reference designator,
//! - the value,
//! - the footprint assignment when the board footprint has a `Library:Name`
//!   link, and
//! - footprint `(property ...)` fields: existing symbol fields with the same
//!   name are updated and missing ones are created with a derived placement
//!   (for example Datasheet, Description or a custom field).
//!
//! Footprints link to schematic symbols by the stable `(path ...)` written by
//! forward annotation. Older boards without a path fall back to a reference
//! match. Board footprints with no schematic symbol are reported as unlinked.
//! Invalid or duplicate references are skipped and reported; the rest of the
//! transfer still applies. Field additions and edits commit with the same
//! undo step.

use std::collections::{BTreeMap, BTreeSet};

use core::project::SchematicData;
use pcb::PcbDesign;

use crate::forward_annotation::component_link_path;

/// Changes made by one back-annotation run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackAnnotationReport {
    /// `(old reference, new reference)` pairs applied to schematic symbols.
    pub references_changed: Vec<(String, String)>,
    /// Schematic symbols whose Value field changed.
    pub values_changed: usize,
    /// Schematic symbols whose Footprint field changed to the board link.
    pub footprints_changed: usize,
    /// Schematic fields other than Value updated from board footprint fields.
    pub fields_changed: usize,
    /// Missing schematic fields created from board footprint fields.
    pub fields_created: usize,
    /// `(old net name, board net name)` pairs applied to schematic labels.
    pub nets_renamed: Vec<(String, String)>,
    /// Schematic labels renamed from board pad/track net names.
    pub labels_renamed: usize,
    /// References of schematic symbols with no board footprint.
    pub unmatched_components: Vec<String>,
    /// Board footprint references with no schematic symbol.
    pub unlinked_footprints: Vec<String>,
    /// Human-readable notes for skipped changes, for example invalid or
    /// duplicate references.
    pub skipped: Vec<String>,
}

impl BackAnnotationReport {
    /// Whether the run changed no schematic field.
    pub fn is_empty(&self) -> bool {
        self.references_changed.is_empty()
            && self.values_changed == 0
            && self.footprints_changed == 0
            && self.fields_changed == 0
            && self.fields_created == 0
            && self.nets_renamed.is_empty()
    }

    /// One-sentence summary for the status bar, without a trailing period.
    pub fn summary(&self) -> String {
        let mut text = format!(
            "Updated schematic from PCB: {} reference(s) changed, {} value(s) changed",
            self.references_changed.len(),
            self.values_changed
        );
        if self.footprints_changed > 0 {
            text.push_str(&format!("; {} footprint(s) changed", self.footprints_changed));
        }
        if self.fields_changed > 0 {
            text.push_str(&format!("; {} field(s) changed", self.fields_changed));
        }
        if self.fields_created > 0 {
            text.push_str(&format!("; {} field(s) created", self.fields_created));
        }
        if !self.nets_renamed.is_empty() {
            text.push_str(&format!("; {} net(s) renamed", self.nets_renamed.len()));
        }
        if !self.unmatched_components.is_empty() {
            text.push_str(&format!(
                "; {} symbol(s) have no board footprint",
                self.unmatched_components.len()
            ));
        }
        if !self.unlinked_footprints.is_empty() {
            text.push_str(&format!(
                "; {} board footprint(s) have no schematic symbol",
                self.unlinked_footprints.len()
            ));
        }
        if !self.skipped.is_empty() {
            text.push_str(&format!("; {} change(s) skipped", self.skipped.len()));
        }
        text
    }
}

/// Apply board footprint references and values back to `data`.
///
/// The caller decides whether the changed data becomes one undo step.
pub fn apply_back_annotation(data: &mut SchematicData, design: &PcbDesign) -> BackAnnotationReport {
    let mut report = BackAnnotationReport::default();
    let matched: Vec<Option<usize>> = data
        .components
        .iter()
        .map(|component| {
            let link_path = component_link_path(data, component).unwrap_or_default();
            (!link_path.is_empty())
                .then(|| design.footprints.iter().position(|footprint| footprint.path == link_path))
                .flatten()
                .or_else(|| {
                    design.footprints.iter().position(|footprint| {
                        footprint.reference_designator == component.reference_designator
                    })
                })
        })
        .collect();

    // Plan the final reference of every component first, so duplicate or
    // invalid renames can be rejected without touching other fields.
    let mut final_references: Vec<String> =
        data.components.iter().map(|component| component.reference_designator.clone()).collect();
    let mut planned: Vec<Option<(String, String)>> = vec![None; data.components.len()];
    for (index, component) in data.components.iter().enumerate() {
        let Some(footprint) = matched[index].and_then(|footprint| design.footprints.get(footprint))
        else {
            report.unmatched_components.push(component.reference_designator.clone());
            continue;
        };
        let new_reference = footprint.reference_designator.trim();
        if new_reference.is_empty() || new_reference == component.reference_designator {
            continue;
        }
        if new_reference.chars().count() > crate::schematic::REFERENCE_MAX_LEN
            || new_reference.chars().any(char::is_whitespace)
        {
            report.skipped.push(format!(
                "Invalid reference '{}' on the board for {}.",
                new_reference, component.reference_designator
            ));
            continue;
        }
        planned[index] = Some((component.reference_designator.clone(), new_reference.to_string()));
        final_references[index] = new_reference.to_string();
    }
    let duplicates: BTreeSet<String> = {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for reference in &final_references {
            *counts.entry(reference.as_str()).or_insert(0) += 1;
        }
        counts
            .into_iter()
            .filter(|(_, count)| *count > 1)
            .map(|(name, _)| name.to_string())
            .collect()
    };
    for (index, plan) in planned.iter_mut().enumerate() {
        if let Some((old, new)) = plan {
            if duplicates.contains(new.as_str()) {
                report.skipped.push(format!(
                    "Reference '{new}' from the board duplicates another symbol; kept {old}."
                ));
                final_references[index] = old.clone();
                *plan = None;
            }
        }
    }

    let sheet_paths: Vec<Option<String>> = data
        .components
        .iter()
        .map(|component| {
            let sheet =
                data.sheets.iter().find(|sheet| sheet.components.contains(&component.id))?;
            data.sheet_instance_path(sheet.id)
        })
        .collect();
    for (index, component) in data.components.iter_mut().enumerate() {
        let sheet_path = sheet_paths[index].clone();
        if let Some((old, new)) = planned[index].take() {
            if crate::schematic::set_component_reference(component, sheet_path.as_deref(), &new) {
                report.references_changed.push((old, new));
            }
        }
        let Some(footprint) = matched[index].and_then(|footprint| design.footprints.get(footprint))
        else {
            continue;
        };
        let value = footprint.value.trim();
        if !value.is_empty() {
            match component.properties.iter_mut().find(|property| property.name == "Value") {
                Some(property) if property.value != value => {
                    property.value = value.to_string();
                    report.values_changed += 1;
                }
                Some(_) => {}
                None => {
                    component.properties.push(core::component::ComponentProperty {
                        name: "Value".to_string(),
                        value: value.to_string(),
                    });
                    report.values_changed += 1;
                }
            }
        }
        let assignment = footprint.name.trim();
        if full_footprint_link(assignment) {
            let current = component
                .properties
                .iter()
                .find(|property| property.name == "Footprint")
                .map(|property| property.value.trim())
                .unwrap_or_default();
            if current != assignment {
                match component.properties.iter_mut().find(|property| property.name == "Footprint")
                {
                    Some(property) => property.value = assignment.to_string(),
                    None => component.properties.push(core::component::ComponentProperty {
                        name: "Footprint".to_string(),
                        value: assignment.to_string(),
                    }),
                }
                report.footprints_changed += 1;
            }
        }
        for (name, field_value) in kicad_parser::footprint_property_fields(footprint) {
            let name = name.trim();
            if name == "Footprint" || !valid_field_name(name) {
                continue;
            }
            let field_value = field_value.trim();
            if field_value.is_empty() {
                continue;
            }
            if let Some(property) = component.properties.iter_mut().find(|p| p.name == name) {
                if property.value != field_value {
                    property.value = field_value.to_string();
                    report.fields_changed += 1;
                }
                continue;
            }
            component.properties.push(core::component::ComponentProperty {
                name: name.to_string(),
                value: field_value.to_string(),
            });
            if !component.property_placements.iter().any(|placement| placement.name == name) {
                component.property_placements.push(core::component::ComponentPropertyPlacement {
                    name: name.to_string(),
                    position: core::Point::new(
                        component.placement.position.x,
                        component.placement.position.y
                            + crate::schematic::COMPONENT_HEIGHT / 2.0
                            + core::component::DEFAULT_PROPERTY_FONT_SIZE,
                    ),
                    rotation: 0.0,
                    justify_left: true,
                    ..Default::default()
                });
            }
            report.fields_created += 1;
        }
    }

    apply_pad_net_names(&mut report, data, design, &matched);

    let matched_footprints: BTreeSet<usize> = matched.iter().flatten().copied().collect();
    report.unlinked_footprints = design
        .footprints
        .iter()
        .enumerate()
        .filter(|(index, _)| !matched_footprints.contains(index))
        .map(|(_, footprint)| footprint.reference_designator.clone())
        .collect();
    report.unlinked_footprints.sort();
    report.unlinked_footprints.dedup();
    report.unmatched_components.sort();
    report
}

/// Rename schematic labels when the board pad or track net names of a derived
/// net agree on a different name.
///
/// A pad without its own net uses the net of a track or via that touches the
/// pad centre. A net with no connected pad, conflicting board names for its
/// pins, or no schematic label is left unchanged.
fn apply_pad_net_names(
    report: &mut BackAnnotationReport,
    data: &mut SchematicData,
    design: &PcbDesign,
    matched: &[Option<usize>],
) {
    use std::collections::HashMap;

    let mut pin_nets: HashMap<(uuid::Uuid, String), String> = HashMap::new();
    for (index, component) in data.components.iter().enumerate() {
        let Some(footprint) = matched[index].and_then(|footprint| design.footprints.get(footprint))
        else {
            continue;
        };
        for pad in footprint.placed_pads() {
            let net_name = pad
                .net_id
                .and_then(|id| design.net_name(id))
                .map(str::to_string)
                .or_else(|| infer_touching_net(design, pad.center));
            if let Some(net_name) = net_name {
                let net_name = net_name.trim();
                if !net_name.is_empty() {
                    pin_nets.insert((component.id, pad.number), net_name.to_string());
                }
            }
        }
    }
    if pin_nets.is_empty() {
        return;
    }
    let connectivity = schematic::derive_connectivity(data);
    let mut renames: Vec<(String, String, Vec<uuid::Uuid>)> = Vec::new();
    for net in &connectivity.nets {
        let names: BTreeSet<&str> = net
            .pins
            .iter()
            .filter_map(|pin| pin_nets.get(&(pin.component_id, pin.pin_number.clone())))
            .map(String::as_str)
            .collect();
        if names.len() != 1 {
            if names.len() > 1 {
                report.skipped.push(format!(
                    "Net '{}' has conflicting board net names; kept the schematic name.",
                    net.name
                ));
            }
            continue;
        }
        let board_name = *names.iter().next().expect("one board net name");
        if board_name == net.name || net.label_ids.is_empty() {
            continue;
        }
        if board_name.chars().count() > crate::schematic::LABEL_NAME_MAX_LEN
            || board_name.chars().any(char::is_control)
        {
            report
                .skipped
                .push(format!("Invalid board net name '{board_name}' for net '{}'.", net.name));
            continue;
        }
        renames.push((net.name.clone(), board_name.to_string(), net.label_ids.clone()));
    }
    for (old_name, board_name, label_ids) in renames {
        let ids: BTreeSet<uuid::Uuid> = label_ids.into_iter().collect();
        let mut changed = 0usize;
        for sheet in &mut data.sheets {
            for label in &mut sheet.labels {
                if ids.contains(&label.id) && label.name != board_name {
                    label.name.clone_from(&board_name);
                    changed += 1;
                }
            }
        }
        if changed > 0 {
            report.nets_renamed.push((old_name, board_name));
            report.labels_renamed += changed;
        }
    }
}

/// Net name of a track or via whose copper touches `center`.
fn infer_touching_net(design: &PcbDesign, center: core::Point) -> Option<String> {
    const TOUCH: f64 = 0.01;
    let near = |point: core::Point| {
        (point.x - center.x).abs() <= TOUCH && (point.y - center.y).abs() <= TOUCH
    };
    for track in &design.tracks {
        if track.net_id.is_nil() {
            continue;
        }
        if track.path.iter().copied().any(near) {
            return design.net_name(track.net_id).map(str::to_string);
        }
    }
    for via in &design.vias {
        if let Some(net_id) = via.net_id
            && !net_id.is_nil()
            && near(via.position)
        {
            return design.net_name(net_id).map(str::to_string);
        }
    }
    None
}

/// Whether a board footprint name is a full `Library:Name` link.
fn full_footprint_link(name: &str) -> bool {
    let Some((library, footprint)) = name.split_once(':') else {
        return false;
    };
    !library.is_empty()
        && !footprint.is_empty()
        && name.chars().count() <= 256
        && !name.chars().any(|character| character.is_whitespace() || character.is_control())
}

fn valid_field_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 128 && !name.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::component::{Component, ComponentProperty};
    use core::sheet::Sheet;
    use pcb::{Footprint, PcbNet};
    use uuid::Uuid;

    fn component(reference: &str, value: &str) -> Component {
        Component {
            id: Uuid::new_v5(&Uuid::NAMESPACE_OID, reference.as_bytes()),
            reference_designator: reference.to_string(),
            properties: vec![
                ComponentProperty { name: "Value".to_string(), value: value.to_string() },
                ComponentProperty { name: "Footprint".to_string(), value: "R:R".to_string() },
            ],
            ..Component::default()
        }
    }

    fn data_with(components: Vec<Component>) -> SchematicData {
        let root = Sheet {
            id: Uuid::new_v5(&Uuid::NAMESPACE_OID, b"root"),
            name: "Root".to_string(),
            components: components.iter().map(|component| component.id).collect(),
            ..Sheet::default()
        };
        SchematicData { sheets: vec![root], components, ..SchematicData::default() }
    }

    fn footprint(id: Uuid, reference: &str, value: &str) -> Footprint {
        Footprint {
            id,
            name: "R_0402".to_string(),
            reference_designator: reference.to_string(),
            value: value.to_string(),
            ..Footprint::default()
        }
    }

    #[test]
    fn copies_reference_and_value_by_link_path_and_falls_back_to_reference() {
        let first = component("R1", "10k");
        let linked = component("R2", "20k");
        let legacy = component("R3", "30k");
        let mut data = data_with(vec![first.clone(), linked.clone(), legacy.clone()]);

        let r1_path = component_link_path(&data, &first).expect("link path");
        let r2_path = component_link_path(&data, &linked).expect("link path");
        let mut design = PcbDesign::default();
        // R1 keeps its reference and gets a new value through the path link.
        design.footprints.push(Footprint {
            path: r1_path.clone(),
            value: "11k".to_string(),
            ..footprint(Uuid::new_v4(), "R1", "11k")
        });
        // R2 was renamed on the board; the path link still finds it.
        design
            .footprints
            .push(Footprint { path: r2_path.clone(), ..footprint(Uuid::new_v4(), "R9", "22k") });
        // R3 is an older board footprint with no path.
        design.footprints.push(footprint(Uuid::new_v4(), "R3", "33k"));
        design.footprints.push(footprint(Uuid::new_v4(), "J1", "CONN"));

        let report = apply_back_annotation(&mut data, &design);
        assert_eq!(report.references_changed, vec![("R2".to_string(), "R9".to_string())]);
        assert_eq!(report.values_changed, 3);
        assert_eq!(report.unlinked_footprints, vec!["J1".to_string()]);
        assert!(report.unmatched_components.is_empty());
        assert_eq!(data.components[0].properties[0].value, "11k");
        assert_eq!(data.components[1].reference_designator, "R9");
        assert_eq!(data.components[1].properties[0].value, "22k");
        assert_eq!(data.components[2].properties[0].value, "33k");
        let sheet_path = data.sheet_instance_path(data.sheets[0].id).expect("sheet path");
        assert_eq!(
            data.components[1].instance_references[0].reference, "R9",
            "the per-instance reference table follows the rename"
        );
        assert_eq!(data.components[1].instance_references[0].path, sheet_path);
        assert!(report.summary().contains("1 reference(s) changed"));
        assert!(!report.is_empty());
    }

    #[test]
    fn copies_footprint_assignment_and_matching_fields() {
        let first = component("R1", "10k");
        let mut data = data_with(vec![first.clone()]);
        data.components[0]
            .properties
            .push(ComponentProperty { name: "MPN".to_string(), value: "OLD".to_string() });
        let link_path = component_link_path(&data, &first).expect("link path");
        let mut design = PcbDesign::default();
        let mut part = Footprint {
            name: "Resistor_SMD:R_0402".to_string(),
            path: link_path,
            ..footprint(Uuid::new_v4(), "R1", "10k")
        };
        part.preserved.push(core::PreservedNode {
            head: "property".to_string(),
            source: "(property \"MPN\" \"ABC-123\" (at 0 0 0) (layer \"F.Fab\"))".to_string(),
        });
        part.preserved.push(core::PreservedNode {
            head: "property".to_string(),
            source: "(property \"Datasheet\" \"https://example.com\" (at 0 0 0) (layer \"F.Fab\"))"
                .to_string(),
        });
        design.footprints.push(part);

        let report = apply_back_annotation(&mut data, &design);
        assert_eq!(report.footprints_changed, 1);
        assert_eq!(report.fields_changed, 1);
        assert_eq!(report.fields_created, 1);
        assert_eq!(report.values_changed, 0);
        let value_of = |name: &str| {
            data.components[0]
                .properties
                .iter()
                .find(|property| property.name == name)
                .map(|property| property.value.clone())
        };
        assert_eq!(value_of("Footprint"), Some("Resistor_SMD:R_0402".to_string()));
        assert_eq!(value_of("MPN"), Some("ABC-123".to_string()));
        // A missing field is created with a derived placement.
        assert_eq!(value_of("Datasheet"), Some("https://example.com".to_string()));
        assert!(
            data.components[0]
                .property_placements
                .iter()
                .any(|placement| placement.name == "Datasheet")
        );
        let summary = report.summary();
        assert!(summary.contains("1 footprint(s) changed"));
        assert!(summary.contains("1 field(s) changed"));
        assert!(summary.contains("1 field(s) created"));
    }

    #[test]
    fn skips_duplicate_board_references_and_reports_unmatched_components() {
        let first = component("R1", "10k");
        let second = component("R2", "20k");
        let mut data = data_with(vec![first.clone(), second.clone()]);
        let first_path = component_link_path(&data, &first).expect("link path");
        let second_path = component_link_path(&data, &second).expect("link path");
        let mut design = PcbDesign::default();
        // Both linked footprints were renamed to the same reference on the board.
        design
            .footprints
            .push(Footprint { path: first_path, ..footprint(Uuid::new_v4(), "R5", "11k") });
        design
            .footprints
            .push(Footprint { path: second_path, ..footprint(Uuid::new_v4(), "R5", "22k") });
        let before = data.components.clone();
        let report = apply_back_annotation(&mut data, &design);
        assert!(report.references_changed.is_empty());
        assert_eq!(report.values_changed, 2);
        assert_eq!(data.components[0].reference_designator, before[0].reference_designator);
        assert_eq!(data.components[1].reference_designator, before[1].reference_designator);
        assert_eq!(report.skipped.len(), 2);
        assert!(report.skipped[0].contains("duplicates another symbol"));

        let empty = data_with(vec![component("R1", "10k")]);
        let mut data = empty;
        let report = apply_back_annotation(&mut data, &PcbDesign::default());
        assert_eq!(report.unmatched_components, vec!["R1".to_string()]);
        assert!(report.is_empty());
        assert!(report.summary().contains("1 symbol(s) have no board footprint"));
    }

    #[test]
    fn renames_schematic_labels_from_board_pad_net_names() {
        use core::component::{ComponentPlacement, ComponentProperty};
        use core::sheet::{Label, LabelPosition, LabelType};
        use core::symbol::{Pin, PinPosition, PinType, Symbol};

        let component = Component {
            id: Uuid::new_v4(),
            reference_designator: "R1".to_string(),
            properties: vec![
                ComponentProperty { name: "Value".to_string(), value: "10k".to_string() },
                ComponentProperty { name: "Footprint".to_string(), value: "R:R_0402".to_string() },
            ],
            placement: ComponentPlacement {
                position: core::Point::new(0.0, 0.0),
                rotation: 0.0,
                unit: 1,
                body_style: 1,
                mirror: None,
            },
            library_id: "Device:R".to_string(),
            ..Component::default()
        };
        let label = Label {
            id: Uuid::new_v4(),
            name: "SIG".to_string(),
            label_type: LabelType::Local,
            position: LabelPosition { x: 0.0, y: 0.0, rotation: 0.0 },
            ..Label::default()
        };
        let mut data = SchematicData {
            symbols: vec![Symbol {
                name: "Device:R".to_string(),
                library: "Device".to_string(),
                pins: vec![Pin {
                    id: Uuid::new_v4(),
                    number: "1".to_string(),
                    name: "~".to_string(),
                    electrical_type: PinType::Passive,
                    position: PinPosition { x: 0.0, y: 0.0, angle: 0.0 },
                    ..Pin::default()
                }],
                ..Symbol::default()
            }],
            sheets: vec![Sheet {
                id: Uuid::new_v4(),
                name: "Root".to_string(),
                components: vec![component.id],
                labels: vec![label],
                ..Sheet::default()
            }],
            components: vec![component.clone()],
            ..SchematicData::default()
        };
        let path = component_link_path(&data, &component).expect("link path");
        let mut design = PcbDesign::default();
        let net_id = Uuid::new_v4();
        design.nets.push(PcbNet { id: net_id, name: "BOARD_SIG".to_string() });
        let mut part = footprint(Uuid::new_v4(), "R1", "10k");
        part.path = path;
        part.pad_positions = vec![pcb::PadPosition {
            number: "1".to_string(),
            net_id: Some(net_id),
            ..Default::default()
        }];
        design.footprints.push(part);

        let report = apply_back_annotation(&mut data, &design);
        assert!(
            report.nets_renamed.iter().any(|(old, new)| old == "/SIG" && new == "BOARD_SIG"),
            "net rename missing: {:?}",
            report.nets_renamed
        );
        assert!(report.labels_renamed >= 1);
        assert!(report.summary().contains("net(s) renamed"));
        assert_eq!(data.sheets[0].labels[0].name, "BOARD_SIG");
    }
}
