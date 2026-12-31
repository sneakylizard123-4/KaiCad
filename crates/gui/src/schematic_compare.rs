//! Summary comparison between two schematic documents.
//!
//! The editor's Compare Schematic with File and Compare Schematic with Local
//! History commands use this deterministic summary. It lists component,
//! sheet, wire, bus, label, graphic and netlist differences as text lines,
//! and computes changed object bounding boxes on every sheet for highlight
//! overlays drawn on the side-by-side canvases.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use core::Point;
use core::component::Component;
use core::project::SchematicData;
use uuid::Uuid;

/// How one schematic object differs between two schematics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GeometryChange {
    /// Present only in the compared schematic.
    Added,
    /// Present only in the current schematic.
    Removed,
    /// Present in both schematics with different geometry or fields.
    Changed,
}

/// One highlighted geometric difference between two schematics.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GeometryDifference {
    /// Sheet that owns the object.
    pub sheet_id: Uuid,
    /// Kind of difference.
    pub change: GeometryChange,
    /// Bounding box `[min_x, min_y, max_x, max_y]` in the current schematic.
    pub current: Option<[f64; 4]>,
    /// Bounding box `[min_x, min_y, max_x, max_y]` in the compared schematic.
    pub compared: Option<[f64; 4]>,
}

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
    lines.extend(compare_netlists_lines(current, other));
    if lines.is_empty() {
        lines.push("No differences detected.".to_string());
    }
    lines
}

fn net_pin_map(data: &SchematicData) -> BTreeMap<String, BTreeSet<String>> {
    let netlist = schematic::derive_netlist(data);
    let mut owners: HashMap<Uuid, String> = HashMap::new();
    for symbol in &netlist.symbols {
        for pin in &symbol.pins {
            owners.insert(pin.id, format!("{}.{}", symbol.name, pin.number));
        }
    }
    let mut nets = BTreeMap::new();
    for net in &netlist.nets {
        let pins: BTreeSet<String> = net
            .pins
            .iter()
            .map(|id| owners.get(id).cloned().unwrap_or_else(|| id.to_string()))
            .collect();
        nets.insert(net.name.clone(), pins);
    }
    nets
}

/// Compare the derived netlists of `current` and `other` by net name and pin.
fn compare_netlists_lines(current: &SchematicData, other: &SchematicData) -> Vec<String> {
    let before = net_pin_map(current);
    let after = net_pin_map(other);
    let names: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    let mut lines = Vec::new();
    let join = |pins: &BTreeSet<String>| pins.iter().cloned().collect::<Vec<_>>().join(", ");
    for name in names {
        let left = before.get(name);
        let right = after.get(name);
        match (left, right) {
            (None, Some(pins)) => lines.push(format!("+ Net {name} ({})", join(pins))),
            (Some(pins), None) => lines.push(format!("- Net {name} ({})", join(pins))),
            (Some(left), Some(right)) if left != right => {
                let added: Vec<String> = right.difference(left).cloned().collect();
                let removed: Vec<String> = left.difference(right).cloned().collect();
                let mut changes = Vec::new();
                for pin in removed {
                    changes.push(format!("-{pin}"));
                }
                for pin in added {
                    changes.push(format!("+{pin}"));
                }
                lines.push(format!("~ Net {name}: pins {}", changes.join(", ")));
            }
            _ => {}
        }
    }
    lines
}

fn bounds_of_points(points: impl Iterator<Item = Point>) -> Option<[f64; 4]> {
    let mut bounds: Option<[f64; 4]> = None;
    for point in points {
        if !point.x.is_finite() || !point.y.is_finite() {
            continue;
        }
        bounds = Some(match bounds {
            None => [point.x, point.y, point.x, point.y],
            Some([x0, y0, x1, y1]) => {
                [x0.min(point.x), y0.min(point.y), x1.max(point.x), y1.max(point.y)]
            }
        });
    }
    bounds
}

fn point_box(point: Point, radius: f64) -> [f64; 4] {
    [point.x - radius, point.y - radius, point.x + radius, point.y + radius]
}

/// All-sheet objects keyed by `(sheet id, kind, id)` with bounds and a
/// comparison signature. Kinds: 0 component, 1 wire, 2 bus, 3 bus entry,
/// 4 junction, 5 no-connect, 6 label, 7 rule area, 8 directive label,
/// 9 sheet pin, 10 sheet graphic.
fn geometry_objects(data: &SchematicData) -> BTreeMap<(Uuid, u8, Uuid), ([f64; 4], String)> {
    let mut objects = BTreeMap::new();
    for sheet in &data.sheets {
        for component_id in &sheet.components {
            let Some(component) = data.components.iter().find(|item| item.id == *component_id)
            else {
                continue;
            };
            let bounds = crate::schematic::resolve_schematic_symbol(data, component)
                .and_then(|symbol| crate::schematic::schematic_symbol_bounds(component, symbol))
                .unwrap_or_else(|| {
                    let position = component.placement.position;
                    [
                        position.x - crate::schematic::COMPONENT_WIDTH / 2.0,
                        position.y - crate::schematic::COMPONENT_HEIGHT / 2.0,
                        position.x + crate::schematic::COMPONENT_WIDTH / 2.0,
                        position.y + crate::schematic::COMPONENT_HEIGHT / 2.0,
                    ]
                });
            objects.insert((sheet.id, 0, component.id), (bounds, format!("{component:?}")));
        }
        for wire in &sheet.wires {
            if let Some(bounds) = bounds_of_points(wire.points.iter().copied()) {
                objects.insert((sheet.id, 1, wire.id), (bounds, format!("{wire:?}")));
            }
        }
        for bus in &sheet.buses {
            if let Some(bounds) = bounds_of_points(bus.points.iter().copied()) {
                objects.insert((sheet.id, 2, bus.id), (bounds, format!("{bus:?}")));
            }
        }
        for entry in &sheet.bus_entries {
            let bounds = bounds_of_points([entry.position, entry.end()].into_iter())
                .expect("bus entry has two finite points");
            objects.insert((sheet.id, 3, entry.id), (bounds, format!("{entry:?}")));
        }
        for junction in &sheet.junctions {
            objects.insert(
                (sheet.id, 4, junction.id),
                (point_box(junction.position, 0.75), format!("{junction:?}")),
            );
        }
        for no_connect in &sheet.no_connects {
            objects.insert(
                (sheet.id, 5, no_connect.id),
                (point_box(no_connect.position, 0.75), format!("{no_connect:?}")),
            );
        }
        for label in &sheet.labels {
            objects.insert(
                (sheet.id, 6, label.id),
                (
                    point_box(Point::new(label.position.x, label.position.y), 2.0),
                    format!("{label:?}"),
                ),
            );
        }
        for area in &sheet.rule_areas {
            if let Some(bounds) = bounds_of_points(area.points.iter().copied()) {
                objects.insert((sheet.id, 7, area.id), (bounds, format!("{area:?}")));
            }
        }
        for directive in &sheet.directive_labels {
            objects.insert(
                (sheet.id, 8, directive.id),
                (point_box(directive.position, 2.0), format!("{directive:?}")),
            );
        }
        for pin in &sheet.pins {
            objects
                .insert((sheet.id, 9, pin.id), (point_box(pin.position, 2.0), format!("{pin:?}")));
        }
        for graphic in &sheet.graphics {
            if let Some(bounds) = crate::schematic::sheet_graphic_bounds(graphic) {
                objects.insert((sheet.id, 10, graphic.id()), (bounds, format!("{graphic:?}")));
            }
        }
    }
    objects
}

/// Compute geometric differences on every sheet between `current` and `other`.
///
/// Objects match by sheet id, kind and stable UUID. A missing object is added
/// or removed; a shared object whose fields or geometry differ is changed.
/// Results are sorted by sheet id, kind and id.
pub(crate) fn compare_schematics_geometry(
    current: &SchematicData,
    other: &SchematicData,
) -> Vec<GeometryDifference> {
    let before = geometry_objects(current);
    let after = geometry_objects(other);
    let keys: BTreeSet<&(Uuid, u8, Uuid)> = before.keys().chain(after.keys()).collect();
    let mut differences = Vec::new();
    for key in keys {
        match (before.get(key), after.get(key)) {
            (Some((bounds, _)), None) => differences.push(GeometryDifference {
                sheet_id: key.0,
                change: GeometryChange::Removed,
                current: Some(*bounds),
                compared: None,
            }),
            (None, Some((bounds, _))) => differences.push(GeometryDifference {
                sheet_id: key.0,
                change: GeometryChange::Added,
                current: None,
                compared: Some(*bounds),
            }),
            (Some((left_bounds, left_sig)), Some((right_bounds, right_sig)))
                if left_sig != right_sig =>
            {
                differences.push(GeometryDifference {
                    sheet_id: key.0,
                    change: GeometryChange::Changed,
                    current: Some(*left_bounds),
                    compared: Some(*right_bounds),
                })
            }
            _ => {}
        }
    }
    differences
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

    #[test]
    fn compare_reports_netlist_changes_and_geometry_differences() {
        let current = fixture_data();
        let mut other = current.clone();
        other.components.clear();
        other.sheets[0].components.clear();
        let lines = compare_schematics_lines(&current, &other);
        assert!(
            lines.iter().any(|line| line.starts_with("- Net ")),
            "netlist lines missing: {lines:?}"
        );
        let geometry = compare_schematics_geometry(&current, &other);
        assert!(geometry.iter().any(|difference| {
            difference.change == GeometryChange::Removed
                && difference.current.is_some()
                && difference.compared.is_none()
        }));
        let reverse = compare_schematics_geometry(&other, &current);
        assert!(reverse.iter().any(|difference| {
            difference.change == GeometryChange::Added
                && difference.current.is_none()
                && difference.compared.is_some()
        }));
    }

    #[test]
    fn geometry_includes_child_sheets_and_sheet_graphics() {
        use core::sheet::{Sheet, SheetGraphic};
        let current = fixture_data();
        let mut other = current.clone();
        let root_id = other
            .sheets
            .iter()
            .find(|sheet| sheet.parent.is_none())
            .or_else(|| other.sheets.first())
            .map(|sheet| sheet.id)
            .expect("root sheet");
        other
            .sheets
            .iter_mut()
            .find(|sheet| sheet.id == root_id)
            .expect("root sheet")
            .graphics
            .push(SheetGraphic::Circle {
                id: Uuid::new_v4(),
                center: Point::new(10.0, 10.0),
                radius: 5.0,
                width: 0.0,
                fill: false,
                preserved: Vec::new(),
            });
        let child_id = Uuid::new_v4();
        other.sheets.push(Sheet {
            id: child_id,
            name: "Child".to_string(),
            parent: Some(root_id),
            wires: vec![core::sheet::Wire {
                id: Uuid::new_v4(),
                points: vec![Point::new(0.0, 0.0), Point::new(10.0, 0.0)],
                ..Default::default()
            }],
            ..Default::default()
        });
        let geometry = compare_schematics_geometry(&current, &other);
        assert!(
            geometry.iter().any(|difference| difference.change == GeometryChange::Added
                && difference.sheet_id == root_id),
            "graphic difference missing: {geometry:?}"
        );
        assert!(
            geometry.iter().any(|difference| difference.change == GeometryChange::Added
                && difference.sheet_id == child_id),
            "child-sheet difference missing: {geometry:?}"
        );
    }

    #[test]
    fn geometry_overlay_marks_moved_symbol_as_changed_on_both_sides() {
        let current = fixture_data();
        let mut other = current.clone();
        other.components[0].placement.position.x += 10.0;
        let geometry = compare_schematics_geometry(&current, &other);
        let changed = geometry
            .iter()
            .find(|difference| difference.change == GeometryChange::Changed)
            .expect("changed component");
        assert!(changed.current.is_some() && changed.compared.is_some());
        assert_ne!(changed.current, changed.compared);
    }
}
