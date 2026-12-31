//! KiCad footprint-association (`.cmp`) file export and import.
//!
//! KiCad 10 keeps its legacy CMP back-annotation path: PCB Editor
//! File > Export > Footprint Association (.cmp) File and Schematic Editor
//! File > Import > Footprint Assignments. A CMP record carries the timestamp
//! path link, reference, value and footprint library link. This bounded port
//! writes CMP files from the board and imports their `Library:Name` footprint
//! assignments into the schematic, matching by timestamp path first and then
//! reference.

use std::collections::BTreeSet;

use core::component::ComponentProperty;
use core::project::SchematicData;
use pcb::PcbDesign;

use crate::forward_annotation::component_link_path;

/// One record read from a CMP file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CmpEntry {
    /// KiCad timestamp (symbol path) used for linking.
    pub timestamp: String,
    /// Footprint reference designator.
    pub reference: String,
    /// Footprint value.
    pub value: String,
    /// `Library:Name` footprint assignment.
    pub footprint: String,
}

/// Summary of one CMP import run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CmpImportReport {
    /// Records read from the file.
    pub entries: usize,
    /// Schematic symbols whose Footprint field changed.
    pub footprints_changed: usize,
    /// Records with no matching schematic symbol or invalid data.
    pub skipped: Vec<String>,
}

impl CmpImportReport {
    /// Whether the import changed nothing in the schematic.
    pub fn is_empty(&self) -> bool {
        self.footprints_changed == 0
    }

    /// One-sentence summary for the status bar, without a trailing period.
    pub fn summary(&self) -> String {
        let mut text = format!(
            "Imported footprint assignments: {} record(s), {} footprint(s) changed",
            self.entries, self.footprints_changed
        );
        if !self.skipped.is_empty() {
            text.push_str(&format!("; {} skipped", self.skipped.len()));
        }
        text
    }
}

/// Write the board footprint associations in KiCad CMP format.
pub fn export_cmp(design: &PcbDesign) -> String {
    let mut footprints: Vec<&pcb::Footprint> = design.footprints.iter().collect();
    footprints.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| left.reference_designator.cmp(&right.reference_designator))
            .then_with(|| left.id.cmp(&right.id))
    });
    let mut output = String::from("Cmp-Mod V01 Created by KaiCad\n");
    for footprint in footprints {
        let timestamp = if footprint.path.trim().is_empty() {
            footprint.reference_designator.as_str()
        } else {
            footprint.path.as_str()
        };
        let module = if footprint.name.contains(':') {
            footprint.name.clone()
        } else if footprint.name.trim().is_empty() {
            String::new()
        } else {
            footprint.name.clone()
        };
        output.push_str("BeginCmp\n");
        output.push_str(&format!("TimeStamp = {timestamp};\n"));
        output.push_str(&format!("Reference = {};\n", footprint.reference_designator));
        output.push_str(&format!("ValeurCmp = {};\n", footprint.value));
        output.push_str(&format!("IdModule  = {module};\n"));
        output.push_str("EndCmp\n");
    }
    output.push_str("EndListe\n");
    output
}

/// Parse the records of a CMP file.
///
/// Unknown keys and blank lines are ignored. A record without a timestamp and
/// reference is skipped. An unclosed `BeginCmp` is an error.
pub fn parse_cmp(text: &str) -> Result<Vec<CmpEntry>, String> {
    let mut entries = Vec::new();
    let mut current: Option<CmpEntry> = None;
    for (line_number, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.eq_ignore_ascii_case("BeginCmp") {
            if current.is_some() {
                return Err(format!("Nested BeginCmp on line {}.", line_number + 1));
            }
            current = Some(CmpEntry::default());
            continue;
        }
        if line.eq_ignore_ascii_case("EndCmp") {
            let Some(entry) = current.take() else {
                return Err(format!("EndCmp without BeginCmp on line {}.", line_number + 1));
            };
            if entry.timestamp.trim().is_empty() && entry.reference.trim().is_empty() {
                continue;
            }
            entries.push(entry);
            continue;
        }
        let Some(entry) = current.as_mut() else {
            continue;
        };
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_end_matches(';').trim().to_string();
        match key.trim().to_ascii_lowercase().as_str() {
            "timestamp" => entry.timestamp = value,
            "reference" => entry.reference = value,
            "valeurcmp" | "value" => entry.value = value,
            "idmodule" | "footprint" => entry.footprint = value,
            _ => {}
        }
    }
    if current.is_some() {
        return Err("CMP file ends before EndCmp.".to_string());
    }
    Ok(entries)
}

/// Apply CMP footprint assignments to `data`.
///
/// The timestamp path is matched first, then the reference designator. Only a
/// non-empty `Library:Name` assignment changes the schematic `Footprint` field.
/// The caller commits the changed data as one undo step.
pub fn apply_cmp_assignments(data: &mut SchematicData, entries: &[CmpEntry]) -> CmpImportReport {
    let mut report = CmpImportReport { entries: entries.len(), ..Default::default() };
    let mut matched = BTreeSet::new();
    for entry in entries {
        let timestamp = entry.timestamp.trim();
        let reference = entry.reference.trim();
        let index = data
            .components
            .iter()
            .position(|component| {
                !timestamp.is_empty()
                    && !timestamp.starts_with('/')
                    && component_link_path(data, component).as_deref() == Some(timestamp)
            })
            .or_else(|| {
                (!timestamp.is_empty() && timestamp.starts_with('/'))
                    .then(|| {
                        data.components.iter().position(|component| {
                            component_link_path(data, component).as_deref() == Some(timestamp)
                        })
                    })
                    .flatten()
            })
            .or_else(|| {
                data.components
                    .iter()
                    .position(|component| component.reference_designator == reference)
            });
        let Some(index) = index else {
            report.skipped.push(format!(
                "No schematic symbol for {}.",
                if reference.is_empty() { timestamp } else { reference }
            ));
            continue;
        };
        if !matched.insert(index) {
            report.skipped.push(format!(
                "Duplicate CMP record for {}.",
                data.components[index].reference_designator
            ));
            continue;
        }
        let assignment = entry.footprint.trim();
        if assignment.is_empty() {
            continue;
        }
        if assignment.chars().count() > 256
            || assignment
                .chars()
                .any(|character| character.is_whitespace() || character.is_control())
        {
            report.skipped.push(format!(
                "Invalid footprint '{}' for {}.",
                assignment, data.components[index].reference_designator
            ));
            continue;
        }
        let component = &mut data.components[index];
        match component.properties.iter_mut().find(|property| property.name == "Footprint") {
            Some(property) if property.value != assignment => {
                property.value = assignment.to_string();
                report.footprints_changed += 1;
            }
            Some(_) => {}
            None => {
                component.properties.push(ComponentProperty {
                    name: "Footprint".to_string(),
                    value: assignment.to_string(),
                });
                report.footprints_changed += 1;
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::component::Component;
    use core::sheet::Sheet;
    use pcb::Footprint;
    use uuid::Uuid;

    fn component(reference: &str) -> Component {
        Component {
            id: Uuid::new_v4(),
            reference_designator: reference.to_string(),
            properties: vec![ComponentProperty {
                name: "Footprint".to_string(),
                value: "R:R_0402".to_string(),
            }],
            ..Component::default()
        }
    }

    #[test]
    fn exports_and_imports_footprint_assignments_by_timestamp_then_reference() {
        let mut data = SchematicData::default();
        let first = component("R1");
        let second = component("R2");
        data.sheets.push(Sheet {
            id: Uuid::new_v4(),
            name: "Root".to_string(),
            components: vec![first.id, second.id],
            ..Sheet::default()
        });
        data.components = vec![first.clone(), second.clone()];
        let first_path = component_link_path(&data, &data.components[0]).expect("path");
        let mut design = PcbDesign::default();
        design.footprints = vec![
            Footprint {
                id: Uuid::new_v4(),
                name: "Resistor_SMD:R_0603".to_string(),
                reference_designator: "R1".to_string(),
                value: "10k".to_string(),
                path: first_path,
                ..Footprint::default()
            },
            Footprint {
                id: Uuid::new_v4(),
                name: "Capacitor_SMD:C_0402".to_string(),
                reference_designator: "R2".to_string(),
                value: "1u".to_string(),
                ..Footprint::default()
            },
        ];
        let text = export_cmp(&design);
        assert!(text.starts_with("Cmp-Mod V01"));
        assert!(text.contains("EndListe"));
        let entries = parse_cmp(&text).expect("parse");
        assert_eq!(entries.len(), 2);
        let first_entry = entries.iter().find(|entry| entry.reference == "R1").expect("R1 entry");
        assert_eq!(first_entry.footprint, "Resistor_SMD:R_0603");
        assert_eq!(first_entry.value, "10k");

        let report = apply_cmp_assignments(&mut data, &entries);
        assert_eq!(report.entries, 2);
        assert_eq!(report.footprints_changed, 2);
        assert!(report.skipped.is_empty());
        assert_eq!(data.components[0].properties[0].value, "Resistor_SMD:R_0603");
        assert_eq!(data.components[1].properties[0].value, "Capacitor_SMD:C_0402");
        // A second run changes nothing.
        let report = apply_cmp_assignments(&mut data, &entries);
        assert!(report.is_empty());
    }

    #[test]
    fn reports_missing_symbols_and_bad_records() {
        let entries = parse_cmp(
            "BeginCmp\nTimeStamp = /nope;\nReference = R9;\nValeurCmp = 1k;\nIdModule = R:R_0402;\nEndCmp\nBeginCmp\nReference = R1;\nEndCmp\n",
        )
        .expect("parse");
        let mut data = SchematicData::default();
        data.components.push(component("R1"));
        let report = apply_cmp_assignments(&mut data, &entries);
        assert_eq!(report.entries, 2);
        assert_eq!(report.footprints_changed, 0);
        assert_eq!(report.skipped.len(), 1);
        assert!(parse_cmp("BeginCmp\nReference = R1;\n").is_err());
        assert!(parse_cmp("EndCmp\n").is_err());
    }
}
