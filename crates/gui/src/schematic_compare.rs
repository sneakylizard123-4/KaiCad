//! Summary comparison between two schematic documents.
//!
//! The editor's Compare Schematic with File and Compare Schematic with Local
//! History commands use this deterministic summary. It lists component,
//! sheet, wire, bus, label and graphic differences as text lines.

use std::collections::{BTreeMap, BTreeSet};

use core::component::Component;
use core::project::SchematicData;

fn component_summary(component: &Component) -> (String, String, String) {
    let value = component
        .properties
        .iter()
        .find(|property| property.name == "Value")
        .map(|property| property.value.clone())
        .unwrap_or_default();
    let footprint = component
        .properties
        .iter()
        .find(|property| property.name == "Footprint")
        .map(|property| property.value.clone())
        .unwrap_or_default();
    (component.library_id.clone(), value, footprint)
}

fn components_by_reference(
    data: &SchematicData,
) -> BTreeMap<String, Vec<(String, String, String)>> {
    let mut map: BTreeMap<String, Vec<(String, String, String)>> = BTreeMap::new();
    for component in &data.components {
        map.entry(component.reference_designator.clone())
            .or_default()
            .push(component_summary(component));
    }
    for entries in map.values_mut() {
        entries.sort();
    }
    map
}

fn count_lines(current: &SchematicData, other: &SchematicData) -> Vec<String> {
    let mut lines = Vec::new();
    let count = |data: &SchematicData, select: fn(&core::sheet::Sheet) -> usize| -> usize {
        data.sheets.iter().map(select).sum()
    };
    for (label, select) in [
        (
            "Wires",
            (|sheet: &core::sheet::Sheet| sheet.wires.len()) as fn(&core::sheet::Sheet) -> usize,
        ),
        ("Buses", |sheet: &core::sheet::Sheet| sheet.buses.len()),
        ("Bus entries", |sheet: &core::sheet::Sheet| sheet.bus_entries.len()),
        ("Junctions", |sheet: &core::sheet::Sheet| sheet.junctions.len()),
        ("No-connects", |sheet: &core::sheet::Sheet| sheet.no_connects.len()),
        ("Labels", |sheet: &core::sheet::Sheet| sheet.labels.len()),
        ("Graphics", |sheet: &core::sheet::Sheet| sheet.graphics.len()),
        ("Rule areas", |sheet: &core::sheet::Sheet| sheet.rule_areas.len()),
        ("Directive labels", |sheet: &core::sheet::Sheet| sheet.directive_labels.len()),
        ("Sheet pins", |sheet: &core::sheet::Sheet| sheet.pins.len()),
    ] {
        let before = count(current, select);
        let after = count(other, select);
        if before != after {
            lines.push(format!("~ {label}: {before} -> {after}"));
        }
    }
    lines
}

/// Produce readable difference lines between `current` and `other`.
pub(crate) fn compare_schematics_lines(
    current: &SchematicData,
    other: &SchematicData,
) -> Vec<String> {
    let mut lines = Vec::new();
    let before = components_by_reference(current);
    let after = components_by_reference(other);
    let references: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    for reference in references {
        let left = before.get(reference).map(Vec::as_slice).unwrap_or(&[]);
        let right = after.get(reference).map(Vec::as_slice).unwrap_or(&[]);
        for index in 0..left.len().max(right.len()) {
            match (left.get(index), right.get(index)) {
                (Some(old), Some(new)) => {
                    if old.0 != new.0 {
                        lines.push(format!("~ Symbol {reference}: Symbol {} -> {}", old.0, new.0));
                    }
                    if old.1 != new.1 {
                        lines.push(format!("~ Symbol {reference}: Value {} -> {}", old.1, new.1));
                    }
                    if old.2 != new.2 {
                        lines.push(format!(
                            "~ Symbol {reference}: Footprint {} -> {}",
                            old.2, new.2
                        ));
                    }
                }
                (None, Some(new)) => {
                    lines.push(format!("+ Symbol {reference} ({}, {}, {})", new.0, new.1, new.2));
                }
                (Some(old), None) => {
                    lines.push(format!("- Symbol {reference} ({}, {}, {})", old.0, old.1, old.2));
                }
                (None, None) => {}
            }
        }
    }
    let before_names: BTreeMap<&str, &str> = current
        .sheets
        .iter()
        .filter(|sheet| sheet.parent.is_some())
        .map(|sheet| (sheet.name.as_str(), sheet.file_name.as_str()))
        .collect();
    let after_names: BTreeMap<&str, &str> = other
        .sheets
        .iter()
        .filter(|sheet| sheet.parent.is_some())
        .map(|sheet| (sheet.name.as_str(), sheet.file_name.as_str()))
        .collect();
    for (name, file) in &after_names {
        match before_names.get(name) {
            None => lines.push(format!("+ Sheet {name} ({file})")),
            Some(old_file) if old_file != file => {
                lines.push(format!("~ Sheet {name}: File {old_file} -> {file}"));
            }
            _ => {}
        }
    }
    for (name, file) in &before_names {
        if !after_names.contains_key(name) {
            lines.push(format!("- Sheet {name} ({file})"));
        }
    }
    let label_names = |data: &SchematicData| -> BTreeMap<String, usize> {
        let mut map = BTreeMap::new();
        for sheet in &data.sheets {
            for label in &sheet.labels {
                *map.entry(label.name.clone()).or_insert(0) += 1;
            }
        }
        map
    };
    let before_labels = label_names(current);
    let after_labels = label_names(other);
    let names: BTreeSet<&String> = before_labels.keys().chain(after_labels.keys()).collect();
    for name in names {
        let left = before_labels.get(name).copied().unwrap_or(0);
        let right = after_labels.get(name).copied().unwrap_or(0);
        if left == 0 && right > 0 {
            lines.push(format!("+ Label {name}"));
        } else if right == 0 && left > 0 {
            lines.push(format!("- Label {name}"));
        }
    }
    lines.extend(count_lines(current, other));
    if lines.is_empty() {
        lines.push("No differences detected.".to_string());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_data() -> SchematicData {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../kicad-parser/tests/fixtures/compat.kicad_sch");
        crate::document::load_schematic(path).expect("fixture loads").data
    }

    #[test]
    fn identical_schematics_report_no_differences() {
        let data = fixture_data();
        assert_eq!(compare_schematics_lines(&data, &data), vec!["No differences detected."]);
    }

    #[test]
    fn compare_reports_component_value_and_count_changes() {
        let current = fixture_data();
        let mut other = current.clone();
        let value = other.components[0]
            .properties
            .iter_mut()
            .find(|property| property.name == "Value")
            .expect("Value field");
        value.value = "22k".to_string();
        other.sheets[0].wires.pop();
        let lines = compare_schematics_lines(&current, &other);
        assert!(lines.iter().any(|line| line.contains("Value 10k -> 22k")), "{lines:?}");
        assert!(lines.iter().any(|line| line.contains("Wires: 2 -> 1")), "{lines:?}");
    }

    #[test]
    fn compare_reports_added_and_removed_symbols() {
        let current = fixture_data();
        let mut other = current.clone();
        other.components.clear();
        let mut added = other.clone();
        added.components = current.components.clone();
        let lines = compare_schematics_lines(&current, &other);
        assert!(lines.iter().any(|line| line.starts_with("- Symbol R1")), "{lines:?}");
        let lines = compare_schematics_lines(&other, &current);
        assert!(lines.iter().any(|line| line.starts_with("+ Symbol R1")), "{lines:?}");
        let _ = added;
    }
}
