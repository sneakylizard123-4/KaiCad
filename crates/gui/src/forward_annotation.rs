//! Forward annotation: update the PCB from the open schematic.
//!
//! KiCad's Tools > Update PCB from Schematic replaces the board footprints,
//! nets and pad net assignments that come from the schematic. This bounded
//! port links the two documents by reference designator:
//!
//! - Every schematic symbol with a `Footprint` field has a board footprint
//!   with the same reference. A missing footprint is created from the resolved
//!   library footprint and placed on a 10 mm grid near the board origin. An
//!   existing footprint keeps its placement; its value and, when the assigned
//!   footprint changed, its geometry are updated.
//! - Pad nets on managed footprints are cleared and then assigned from the
//!   schematic nets. A board net with the same name is reused; a missing one
//!   is created.
//! - Symbols without a footprint field, footprints that cannot be resolved and
//!   pins without a matching pad are reported. Board footprints without a
//!   schematic symbol are reported but not deleted.
//!
//! New footprint and net ids are derived deterministically from the schematic
//! ids, so a second run does not duplicate footprints or nets.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use core::component::Component;
use core::project::SchematicData;
use core::symbol::Symbol;
use pcb::footprint::Footprint;
use pcb::{PcbDesign, PcbNet};
use uuid::Uuid;

use crate::schematic::ComponentAttribute;

/// Spacing between new footprints placed by forward annotation, in millimetres.
const NEW_FOOTPRINT_PITCH: f64 = 10.0;
/// Origin of the grid for new footprints, in millimetres.
const NEW_FOOTPRINT_ORIGIN: f64 = 20.0;
/// Number of new footprints per grid row.
const NEW_FOOTPRINT_COLUMNS: usize = 10;

/// Changes made by one forward-annotation run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ForwardAnnotationReport {
    /// Board footprints created from schematic symbols.
    pub created_footprints: usize,
    /// Board footprints whose value or footprint geometry changed.
    pub updated_footprints: usize,
    /// Matched board footprints that already had the same value and geometry.
    pub unchanged_footprints: usize,
    /// Board nets created from schematic nets.
    pub nets_created: usize,
    /// Footprint pads whose net assignment changed, including cleared pads.
    pub pad_nets_changed: usize,
    /// References of symbols without a `Footprint` field.
    pub skipped_without_footprint: Vec<String>,
    /// `(reference, footprint)` pairs whose library footprint could not be loaded.
    pub missing_footprints: Vec<(String, String)>,
    /// Schematic pins whose number has no pad on the board footprint.
    pub unmatched_pins: usize,
    /// Board footprint references that have no schematic symbol.
    pub unlinked_board_footprints: Vec<String>,
}

impl ForwardAnnotationReport {
    /// One-sentence summary for the status bar, without a trailing period.
    pub fn summary(&self) -> String {
        let mut text = format!(
            "Updated PCB from schematic: {} footprint(s) created, {} updated, {} unchanged; {} net(s) created; {} pad net(s) changed",
            self.created_footprints,
            self.updated_footprints,
            self.unchanged_footprints,
            self.nets_created,
            self.pad_nets_changed
        );
        if !self.skipped_without_footprint.is_empty() {
            text.push_str(&format!(
                "; {} symbol(s) without a footprint field",
                self.skipped_without_footprint.len()
            ));
        }
        if !self.missing_footprints.is_empty() {
            text.push_str(&format!(
                "; {} footprint(s) could not be loaded",
                self.missing_footprints.len()
            ));
        }
        if self.unmatched_pins > 0 {
            text.push_str(&format!("; {} pin(s) without a matching pad", self.unmatched_pins));
        }
        if !self.unlinked_board_footprints.is_empty() {
            text.push_str(&format!(
                "; {} board footprint(s) have no schematic symbol",
                self.unlinked_board_footprints.len()
            ));
        }
        text
    }
}

/// Derive the netlist from `data` and update `design` from it.
///
/// `resolve_footprint` is called with a `Library:Footprint` cache key and
/// returns the parsed library footprint, or `None` when it is unavailable.
pub fn update_pcb_from_schematic(
    data: &SchematicData,
    design: &mut PcbDesign,
    resolve_footprint: &mut dyn FnMut(&str) -> Option<Footprint>,
) -> ForwardAnnotationReport {
    let netlist = schematic::derive_netlist(data);
    apply_netlist_to_board(&netlist, data, design, resolve_footprint)
}

/// Transfer schematic net-class assignments to the board.
///
/// Each derived net that has at least one schematic net class is moved into
/// its highest-precedence matching board net class. `precedence` lists class
/// names in order; names not listed follow in sorted order. A missing board
/// class is created without limits. Nets with no schematic class keep their
/// existing board membership. Returns the number of board nets whose class
/// membership changed.
pub fn apply_schematic_net_classes(
    data: &SchematicData,
    design: &mut PcbDesign,
    precedence: &[String],
) -> usize {
    let connectivity = schematic::derive_connectivity(data);
    let assignments = schematic::derive_class_assignments(data);
    let mut chosen: BTreeMap<String, String> = BTreeMap::new();
    for net in &connectivity.nets {
        let classes = assignments.for_net(net.id);
        if classes.is_empty() {
            continue;
        }
        let mut ordered: Vec<&String> = classes.iter().collect();
        ordered.sort_by_key(|class| {
            precedence.iter().position(|name| name == *class).unwrap_or(usize::MAX)
        });
        if let Some(class) = ordered.first() {
            let class = class.trim();
            if !class.is_empty() && !class.chars().any(char::is_control) {
                chosen.insert(net.name.clone(), class.to_string());
            }
        }
    }
    let mut changed = 0usize;
    for (net_name, class_name) in chosen {
        let Some(board_net) = design.nets.iter().find(|net| net.name == net_name) else {
            continue;
        };
        let net_name = board_net.name.clone();
        let mut membership_changed = false;
        for class in &mut design.net_classes {
            if class.name != class_name && class.members.iter().any(|name| name == &net_name) {
                class.members.retain(|name| name != &net_name);
                membership_changed = true;
            }
        }
        if let Some(class) = design.net_classes.iter_mut().find(|class| class.name == class_name) {
            if !class.members.iter().any(|name| name == &net_name) {
                class.members.push(net_name.clone());
                class.members.sort();
                membership_changed = true;
            }
        } else {
            design.net_classes.push(pcb::constraints::NetClass {
                name: class_name,
                members: vec![net_name.clone()],
                ..Default::default()
            });
            membership_changed = true;
        }
        if membership_changed {
            changed += 1;
        }
    }
    changed
}

/// Update `design` from an already derived netlist and its schematic data.
pub fn apply_netlist_to_board(
    netlist: &schematic::Netlist,
    data: &SchematicData,
    design: &mut PcbDesign,
    resolve_footprint: &mut dyn FnMut(&str) -> Option<Footprint>,
) -> ForwardAnnotationReport {
    let mut report = ForwardAnnotationReport::default();

    let mut components: HashMap<&str, &Component> = HashMap::new();
    for component in &data.components {
        components.entry(component.reference_designator.as_str()).or_insert(component);
    }

    let mut pin_owners: HashMap<Uuid, (String, String)> = HashMap::new();
    for symbol in &netlist.symbols {
        for pin in &symbol.pins {
            pin_owners.insert(pin.id, (symbol.name.clone(), pin.number.clone()));
        }
    }

    let mut symbols: Vec<&Symbol> = netlist.symbols.iter().collect();
    symbols.sort_by(|left, right| left.name.cmp(&right.name).then(left.id.cmp(&right.id)));
    let all_references: BTreeSet<String> =
        symbols.iter().map(|symbol| symbol.name.clone()).collect();
    let mut managed_references: BTreeSet<String> = BTreeSet::new();

    let mut slot = 0usize;
    for symbol in &symbols {
        let reference = symbol.name.as_str();
        let component = components.get(reference).copied();
        if component
            .is_some_and(|component| ComponentAttribute::ExcludeFromBoard.excluded(component))
        {
            continue;
        }
        let footprint_field = component.and_then(|component| property(component, "Footprint"));
        let footprint_field = footprint_field.map(str::trim).unwrap_or_default();
        if footprint_field.is_empty() {
            report.skipped_without_footprint.push(reference.to_string());
            continue;
        }
        managed_references.insert(reference.to_string());
        let value = component
            .and_then(|component| property(component, "Value"))
            .unwrap_or_default()
            .to_string();

        if let Some(index) = design
            .footprints
            .iter()
            .position(|footprint| footprint.reference_designator == reference)
        {
            let existing = &mut design.footprints[index];
            let mut changed = false;
            if !footprint_name_matches(&existing.name, footprint_field) {
                match resolve_footprint(footprint_field) {
                    Some(loaded) => {
                        let mut replacement = loaded;
                        replacement.id = existing.id;
                        replacement.reference_designator = reference.to_string();
                        replacement.value = value.clone();
                        replacement.position = existing.position;
                        replacement.rotation = existing.rotation;
                        replacement.layer = existing.layer.clone();
                        replacement.reference_text = existing.reference_text.clone();
                        replacement.value_text = existing.value_text.clone();
                        for pad in &mut replacement.pad_positions {
                            pad.net_id = None;
                        }
                        *existing = replacement;
                        changed = true;
                    }
                    None => report
                        .missing_footprints
                        .push((reference.to_string(), footprint_field.to_string())),
                }
            }
            if existing.value != value {
                existing.value = value;
                changed = true;
            }
            if changed {
                report.updated_footprints += 1;
            } else {
                report.unchanged_footprints += 1;
            }
        } else {
            let Some(loaded) = resolve_footprint(footprint_field) else {
                report
                    .missing_footprints
                    .push((reference.to_string(), footprint_field.to_string()));
                continue;
            };
            let mut footprint = loaded;
            footprint.id = new_footprint_id(design, &symbol.id);
            footprint.reference_designator = reference.to_string();
            footprint.value = value;
            footprint.position = new_footprint_position(slot);
            footprint.rotation = 0.0;
            for pad in &mut footprint.pad_positions {
                pad.net_id = None;
            }
            slot += 1;
            design.footprints.push(footprint);
            report.created_footprints += 1;
        }
    }

    let footprint_by_reference: HashMap<String, usize> = design
        .footprints
        .iter()
        .enumerate()
        .filter(|(_, footprint)| managed_references.contains(&footprint.reference_designator))
        .map(|(index, footprint)| (footprint.reference_designator.clone(), index))
        .collect();

    let mut desired: HashMap<(usize, usize), Uuid> = HashMap::new();
    let mut nets: Vec<&core::net::Net> = netlist.nets.iter().collect();
    nets.sort_by(|left, right| left.name.cmp(&right.name).then(left.id.cmp(&right.id)));
    for net in nets {
        let mut assignments: Vec<(usize, usize)> = Vec::new();
        for pin_id in &net.pins {
            let Some((reference, number)) = pin_owners.get(pin_id) else {
                continue;
            };
            let Some(footprint_index) = footprint_by_reference.get(reference).copied() else {
                report.unmatched_pins += 1;
                continue;
            };
            let footprint = &design.footprints[footprint_index];
            let mut matched = false;
            for (pad_index, pad) in footprint.pad_positions.iter().enumerate() {
                if pad.number == *number {
                    assignments.push((footprint_index, pad_index));
                    matched = true;
                }
            }
            if !matched {
                report.unmatched_pins += 1;
            }
        }
        if assignments.is_empty() {
            continue;
        }
        let net_id = match design.nets.iter().find(|candidate| candidate.name == net.name) {
            Some(existing) => existing.id,
            None => {
                let id = new_net_id(design, &net.id);
                design.nets.push(PcbNet { id, name: net.name.clone() });
                report.nets_created += 1;
                id
            }
        };
        for assignment in assignments {
            desired.insert(assignment, net_id);
        }
    }

    // Apply the desired pad nets. Managed pads without a schematic net lose
    // any previous assignment; unmanaged footprints are left untouched.
    for footprint in &mut design.footprints {
        if !managed_references.contains(&footprint.reference_designator) {
            continue;
        }
        for (pad_index, pad) in footprint.pad_positions.iter_mut().enumerate() {
            let footprint_index = footprint_by_reference[&footprint.reference_designator];
            let target = desired.get(&(footprint_index, pad_index)).copied();
            if pad.net_id != target {
                pad.net_id = target;
                report.pad_nets_changed += 1;
            }
        }
    }

    report.unlinked_board_footprints = design
        .footprints
        .iter()
        .filter(|footprint| !all_references.contains(&footprint.reference_designator))
        .map(|footprint| footprint.reference_designator.clone())
        .collect();
    report.unlinked_board_footprints.sort();
    report.unlinked_board_footprints.dedup();
    report.skipped_without_footprint.sort();
    report.missing_footprints.sort();
    report
}

fn property<'a>(component: &'a Component, name: &str) -> Option<&'a str> {
    component
        .properties
        .iter()
        .find(|property| property.name == name)
        .map(|property| property.value.as_str())
}

/// Whether a placed footprint name matches a `Library:Footprint` cache key.
///
/// Board footprints store the footprint name without the library nickname; a
/// document may also keep the full cache key.
fn footprint_name_matches(board_name: &str, library_id: &str) -> bool {
    board_name == library_id
        || library_id
            .split_once(':')
            .is_some_and(|(_, name)| !name.is_empty() && board_name == name)
}

fn new_footprint_id(design: &PcbDesign, component_id: &Uuid) -> Uuid {
    let mut salt = 0u32;
    loop {
        let source = if salt == 0 {
            "kaicad-forward-annotation-footprint".to_string()
        } else {
            format!("kaicad-forward-annotation-footprint|{salt}")
        };
        let id = Uuid::new_v5(component_id, source.as_bytes());
        if design.footprints.iter().all(|footprint| footprint.id != id) {
            return id;
        }
        salt += 1;
    }
}

fn new_net_id(design: &PcbDesign, net_id: &Uuid) -> Uuid {
    let mut salt = 0u32;
    loop {
        let source = if salt == 0 {
            "kaicad-forward-annotation-net".to_string()
        } else {
            format!("kaicad-forward-annotation-net|{salt}")
        };
        let id = Uuid::new_v5(net_id, source.as_bytes());
        if design.nets.iter().all(|net| net.id != id) {
            return id;
        }
        salt += 1;
    }
}

fn new_footprint_position(index: usize) -> core::Point {
    let column = (index % NEW_FOOTPRINT_COLUMNS) as f64;
    let row = (index / NEW_FOOTPRINT_COLUMNS) as f64;
    core::Point::new(
        NEW_FOOTPRINT_ORIGIN + column * NEW_FOOTPRINT_PITCH,
        NEW_FOOTPRINT_ORIGIN + row * NEW_FOOTPRINT_PITCH,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::Point;
    use core::component::ComponentProperty;
    use core::symbol::Pin;

    const RESISTOR_MOD: &str = r#"(footprint "R_0402" (version 20240108) (generator pcbnew)
        (layer "F.Cu")
        (property "Reference" "REF**" (at 0 0 0) (layer "F.SilkS"))
        (pad "1" smd roundrect (at -0.5 0 0) (size 0.6 0.6) (layers "F.Cu" "F.Paste" "F.Mask") (roundrect_rratio 0.2))
        (pad "2" smd roundrect (at 0.5 0 0) (size 0.6 0.6) (layers "F.Cu" "F.Paste" "F.Mask") (roundrect_rratio 0.2))
    )"#;

    fn component(reference: &str, footprint: &str, value: &str) -> Component {
        Component {
            id: Uuid::new_v5(&Uuid::NAMESPACE_OID, reference.as_bytes()),
            reference_designator: reference.to_string(),
            properties: vec![
                ComponentProperty { name: "Footprint".to_string(), value: footprint.to_string() },
                ComponentProperty { name: "Value".to_string(), value: value.to_string() },
            ],
            ..Component::default()
        }
    }

    fn symbol(component: &Component, pins: &[&str]) -> Symbol {
        Symbol {
            id: component.id,
            name: component.reference_designator.clone(),
            pins: pins
                .iter()
                .enumerate()
                .map(|(index, number)| Pin {
                    id: Uuid::new_v5(&component.id, format!("pin-{number}-{index}").as_bytes()),
                    number: (*number).to_string(),
                    ..Pin::default()
                })
                .collect(),
            ..Symbol::default()
        }
    }

    fn netlist(
        components: &[Component],
        connections: &[(&str, &[(&str, &str)])],
    ) -> schematic::Netlist {
        let symbols: Vec<Symbol> =
            components.iter().map(|component| symbol(component, &["1", "2", "9"])).collect();
        let find_pin = |reference: &str, number: &str| -> Uuid {
            symbols
                .iter()
                .find(|symbol| symbol.name == reference)
                .and_then(|symbol| symbol.pins.iter().find(|pin| pin.number == number))
                .map(|pin| pin.id)
                .expect("pin exists")
        };
        let nets = connections
            .iter()
            .map(|(name, pins)| core::net::Net {
                id: Uuid::new_v5(&Uuid::NAMESPACE_OID, name.as_bytes()),
                name: (*name).to_string(),
                pins: pins.iter().map(|(reference, number)| find_pin(reference, number)).collect(),
                ..core::net::Net::default()
            })
            .collect();
        schematic::Netlist {
            id: Uuid::new_v5(&Uuid::NAMESPACE_OID, b"netlist"),
            nets,
            symbols,
            connections: Vec::new(),
        }
    }

    fn resolve(library_id: &str) -> Option<Footprint> {
        match library_id {
            "Resistor_SMD:R_0402" => Some(
                kicad_parser::parse_footprint(RESISTOR_MOD).expect("footprint parses").footprint,
            ),
            "Resistor_SMD:R_0603" => Some(
                kicad_parser::parse_footprint(&RESISTOR_MOD.replace("\"R_0402\"", "\"R_0603\""))
                    .expect("footprint parses")
                    .footprint,
            ),
            _ => None,
        }
    }

    fn schematic_data(components: Vec<Component>) -> SchematicData {
        SchematicData { components, ..SchematicData::default() }
    }

    #[test]
    fn creates_footprints_nets_and_pad_assignments_and_is_idempotent() {
        let components = vec![
            component("R1", "Resistor_SMD:R_0402", "10k"),
            component("R2", "Resistor_SMD:R_0402", "20k"),
        ];
        let data = schematic_data(components.clone());
        let netlist = netlist(
            &components,
            &[("SIG", &[("R1", "1"), ("R2", "1")]), ("GND", &[("R1", "2"), ("R2", "2")])],
        );
        let mut design = PcbDesign::default();
        let mut resolver = resolve;
        let report = apply_netlist_to_board(&netlist, &data, &mut design, &mut resolver);

        assert_eq!(report.created_footprints, 2);
        assert_eq!(report.updated_footprints, 0);
        assert_eq!(report.nets_created, 2);
        assert_eq!(report.pad_nets_changed, 4);
        assert!(report.missing_footprints.is_empty());
        assert!(report.unlinked_board_footprints.is_empty());
        assert_eq!(design.footprints.len(), 2);
        assert_eq!(design.nets.len(), 2);
        let r1 = design
            .footprints
            .iter()
            .find(|footprint| footprint.reference_designator == "R1")
            .expect("R1");
        assert_eq!(r1.value, "10k");
        assert_eq!(r1.name, "R_0402");
        assert_eq!(r1.position, new_footprint_position(0));
        let sig = design.nets.iter().find(|net| net.name == "SIG").expect("SIG");
        let gnd = design.nets.iter().find(|net| net.name == "GND").expect("GND");
        assert_eq!(r1.pad_positions[0].net_id, Some(sig.id));
        assert_eq!(r1.pad_positions[1].net_id, Some(gnd.id));
        let r2 = design
            .footprints
            .iter()
            .find(|footprint| footprint.reference_designator == "R2")
            .expect("R2");
        assert_eq!(r2.pad_positions[0].net_id, Some(sig.id));
        assert_eq!(r2.pad_positions[1].net_id, Some(gnd.id));

        // A second run keeps the same footprints and nets and changes nothing.
        let before = design.clone();
        let report = apply_netlist_to_board(&netlist, &data, &mut design, &mut resolver);
        assert_eq!(report.created_footprints, 0);
        assert_eq!(report.updated_footprints, 0);
        assert_eq!(report.unchanged_footprints, 2);
        assert_eq!(report.nets_created, 0);
        assert_eq!(report.pad_nets_changed, 0);
        assert_eq!(design, before);
    }

    #[test]
    fn updates_values_geometry_and_clears_removed_connections() {
        let components = vec![
            component("R1", "Resistor_SMD:R_0402", "10k"),
            component("R2", "Resistor_SMD:R_0402", "20k"),
        ];
        let data = schematic_data(components.clone());
        let mut design = PcbDesign::default();
        let mut resolver = resolve;
        let initial = netlist(
            &components,
            &[("SIG", &[("R1", "1"), ("R2", "1")]), ("GND", &[("R1", "2"), ("R2", "2")])],
        );
        apply_netlist_to_board(&initial, &data, &mut design, &mut resolver);

        let mut changed_components = components.clone();
        changed_components[0].properties[1].value = "33k".to_string();
        let changed_data = schematic_data(changed_components.clone());
        let changed_netlist = netlist(&changed_components, &[("SIG", &[("R1", "1"), ("R2", "1")])]);
        let report =
            apply_netlist_to_board(&changed_netlist, &changed_data, &mut design, &mut resolver);
        assert_eq!(report.created_footprints, 0);
        assert_eq!(report.updated_footprints, 1);
        assert_eq!(report.unchanged_footprints, 1);
        let r1 = design
            .footprints
            .iter()
            .find(|footprint| footprint.reference_designator == "R1")
            .expect("R1");
        assert_eq!(r1.value, "33k");
        // GND is no longer in the schematic: both pads lost their net.
        assert_eq!(report.pad_nets_changed, 2);
        assert!(r1.pad_positions[1].net_id.is_none());
        let r2 = design
            .footprints
            .iter()
            .find(|footprint| footprint.reference_designator == "R2")
            .expect("R2");
        assert!(r2.pad_positions[1].net_id.is_none());

        // Changing the footprint field replaces the geometry and keeps placement.
        let position = r1.position;
        let mut footprint_changed = changed_components.clone();
        footprint_changed[0].properties[0].value = "Resistor_SMD:R_0603".to_string();
        let changed_data = schematic_data(footprint_changed.clone());
        let report =
            apply_netlist_to_board(&changed_netlist, &changed_data, &mut design, &mut resolver);
        assert_eq!(report.updated_footprints, 1);
        assert!(report.missing_footprints.is_empty());
        let r1 = design
            .footprints
            .iter()
            .find(|footprint| footprint.reference_designator == "R1")
            .expect("R1");
        assert_eq!(r1.name, "R_0603");
        assert_eq!(r1.position, position);
        // The replacement cleared the old pad nets; SIG is assigned again.
        let sig = design.nets.iter().find(|net| net.name == "SIG").expect("SIG");
        assert_eq!(r1.pad_positions[0].net_id, Some(sig.id));
        assert!(r1.pad_positions[1].net_id.is_none());
    }

    #[test]
    fn reports_missing_footprints_skipped_symbols_unmatched_pins_and_unlinked_footprints() {
        let components = vec![
            component("R1", "Resistor_SMD:R_0402", "10k"),
            component("R2", "", "20k"),
            component("R3", "Missing:Part", "30k"),
        ];
        let data = schematic_data(components.clone());
        let netlist =
            netlist(&components, &[("SIG", &[("R1", "1"), ("R3", "1")]), ("GND", &[("R1", "9")])]);
        let mut design = PcbDesign::default();
        let unlinked = Footprint { reference_designator: "J1".to_string(), ..Footprint::default() };
        design.footprints.push(unlinked);
        let mut resolver = resolve;
        let report = apply_netlist_to_board(&netlist, &data, &mut design, &mut resolver);
        assert_eq!(report.created_footprints, 1);
        assert_eq!(report.skipped_without_footprint, vec!["R2".to_string()]);
        assert_eq!(report.missing_footprints, vec![("R3".to_string(), "Missing:Part".to_string())]);
        assert_eq!(report.unlinked_board_footprints, vec!["J1".to_string()]);
        // Only R1 pin 1 resolved to a pad; R3 has no footprint and R1 has no pad 9.
        assert_eq!(report.unmatched_pins, 2);
        assert_eq!(report.nets_created, 1);
        assert_eq!(report.pad_nets_changed, 1);
        let summary = report.summary();
        assert!(summary.contains("1 footprint(s) created"));
        assert!(summary.contains("1 symbol(s) without a footprint field"));
        assert!(summary.contains("1 footprint(s) could not be loaded"));
        assert!(summary.contains("1 board footprint(s) have no schematic symbol"));
    }

    #[test]
    fn excluded_symbol_keeps_its_board_footprint_untouched() {
        let mut excluded = component("R1", "Resistor_SMD:R_0402", "10k");
        excluded.preserved.push(core::PreservedNode {
            head: "on_board".to_string(),
            source: "(on_board no)".to_string(),
        });
        let components = vec![excluded];
        let data = schematic_data(components.clone());
        let netlist = netlist(&components, &[("SIG", &[("R1", "1")])]);
        let mut design = PcbDesign::default();
        let net = Uuid::new_v4();
        design.nets.push(PcbNet { id: net, name: "SIG".to_string() });
        let mut existing = resolve("Resistor_SMD:R_0402").expect("footprint");
        existing.reference_designator = "R1".to_string();
        existing.id = Uuid::new_v4();
        existing.pad_positions[0].net_id = Some(net);
        design.footprints.push(existing);
        let before = design.clone();
        let mut resolver = resolve;
        let report = apply_netlist_to_board(&netlist, &data, &mut design, &mut resolver);
        assert_eq!(report.created_footprints, 0);
        assert_eq!(report.pad_nets_changed, 0);
        assert_eq!(design, before);
    }

    #[test]
    fn transfers_schematic_net_classes_with_precedence() {
        use core::sheet::{
            DirectiveField, DirectiveLabel, Label, LabelPosition, LabelType, Sheet, Wire,
        };
        let components = vec![component("R1", "Resistor_SMD:R_0402", "10k")];
        let mut data = schematic_data(components);
        data.sheets = vec![Sheet {
            id: Uuid::new_v4(),
            name: "Root".to_string(),
            wires: vec![Wire {
                id: Uuid::new_v4(),
                points: vec![Point::new(0.0, 0.0), Point::new(10.16, 0.0)],
                ..Wire::default()
            }],
            labels: vec![Label {
                id: Uuid::new_v4(),
                name: "SIG".to_string(),
                label_type: LabelType::Global,
                position: LabelPosition { x: 10.16, y: 0.0, rotation: 0.0 },
                ..Label::default()
            }],
            directive_labels: vec![
                DirectiveLabel {
                    id: Uuid::new_v4(),
                    position: Point::new(2.54, 0.0),
                    fields: vec![DirectiveField {
                        name: "Net Class".to_string(),
                        value: "Power".to_string(),
                        ..DirectiveField::default()
                    }],
                    ..DirectiveLabel::default()
                },
                DirectiveLabel {
                    id: Uuid::new_v4(),
                    position: Point::new(5.08, 0.0),
                    fields: vec![DirectiveField {
                        name: "Net Class".to_string(),
                        value: "Fast".to_string(),
                        ..DirectiveField::default()
                    }],
                    ..DirectiveLabel::default()
                },
            ],
            ..Sheet::default()
        }];
        let mut design = PcbDesign::default();
        design.nets.push(PcbNet { id: Uuid::new_v4(), name: "SIG".to_string() });
        design.net_classes.push(pcb::constraints::NetClass {
            name: "Power".to_string(),
            members: Vec::new(),
            clearance: Some(0.5),
            ..Default::default()
        });

        let changed = apply_schematic_net_classes(&data, &mut design, &["Fast".to_string()]);
        assert_eq!(changed, 1);
        let fast = design.net_classes.iter().find(|class| class.name == "Fast").expect("Fast");
        assert_eq!(fast.members, vec!["SIG".to_string()]);
        let power = design.net_classes.iter().find(|class| class.name == "Power").expect("Power");
        assert!(power.members.is_empty());
        assert_eq!(power.clearance, Some(0.5));

        let changed = apply_schematic_net_classes(&data, &mut design, &["Power".to_string()]);
        assert_eq!(changed, 1);
        let fast = design.net_classes.iter().find(|class| class.name == "Fast").expect("Fast");
        assert!(fast.members.is_empty());
        let power = design.net_classes.iter().find(|class| class.name == "Power").expect("Power");
        assert_eq!(power.members, vec!["SIG".to_string()]);
    }

    #[test]
    fn update_from_schematic_handles_an_empty_schematic() {
        let mut design = PcbDesign::default();
        let mut resolver = resolve;
        let report =
            update_pcb_from_schematic(&SchematicData::default(), &mut design, &mut resolver);
        assert_eq!(report, ForwardAnnotationReport::default());
        assert!(report.summary().starts_with("Updated PCB from schematic:"));
    }
}
