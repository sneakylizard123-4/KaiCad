//! Geographic re-annotation of board footprints.
//!
//! KiCad's PCB Editor > Tools > Geographical Reannotate assigns new reference
//! designators from footprint positions. This module groups footprints by their
//! alphabetic reference prefix, orders each prefix by position and numbers the
//! footprints from the configured start.

use uuid::Uuid;

use crate::PcbDesign;

/// Options for one geographic re-annotation run.
#[derive(Debug, Clone, PartialEq)]
pub struct GeographicReannotationOptions {
    /// Sort rows first (Y, then X) when true; columns first (X, then Y) when
    /// false.
    pub row_major: bool,
    /// Position rounding step in millimetres. Positions inside the same step
    /// count as equal and fall back to the other axis.
    pub grid: f64,
    /// First reference number for every prefix.
    pub start_number: u32,
}

impl Default for GeographicReannotationOptions {
    fn default() -> Self {
        Self { row_major: true, grid: 1.0, start_number: 1 }
    }
}

/// The alphabetic prefix of a reference designator, without trailing digits.
///
/// A reference with no leading letters gets the fallback prefix `U`.
pub fn reference_prefix(reference: &str) -> String {
    let prefix: String =
        reference.trim().chars().take_while(|character| character.is_ascii_alphabetic()).collect();
    if prefix.is_empty() { "U".to_string() } else { prefix }
}

/// Assign new references to footprints from their board position.
///
/// Returns `(old reference, new reference)` pairs for the footprints whose
/// reference changed, sorted by old reference. The result is deterministic:
/// equal positions fall back to the other axis and then the footprint UUID.
pub fn reannotate_geographically(
    design: &mut PcbDesign,
    options: GeographicReannotationOptions,
) -> Vec<(String, String)> {
    let grid = if options.grid.is_finite() && options.grid > 0.0 { options.grid } else { 1.0 };
    let start = options.start_number.max(1);
    let mut groups: std::collections::BTreeMap<String, Vec<usize>> =
        std::collections::BTreeMap::new();
    for (index, footprint) in design.footprints.iter().enumerate() {
        groups.entry(reference_prefix(&footprint.reference_designator)).or_default().push(index);
    }
    let mut changes = Vec::new();
    for (prefix, mut indices) in groups {
        let rounded = |value: f64| -> i64 {
            let scaled = value / grid;
            if !scaled.is_finite() { 0 } else { scaled.round() as i64 }
        };
        indices.sort_by(|&left, &right| {
            let a = &design.footprints[left];
            let b = &design.footprints[right];
            let key = |footprint: &crate::Footprint| -> (i64, i64, Uuid) {
                if options.row_major {
                    (rounded(footprint.position.y), rounded(footprint.position.x), footprint.id)
                } else {
                    (rounded(footprint.position.x), rounded(footprint.position.y), footprint.id)
                }
            };
            key(a).cmp(&key(b))
        });
        for (offset, index) in indices.into_iter().enumerate() {
            let footprint = &mut design.footprints[index];
            let reference = format!("{prefix}{}", start + offset as u32);
            if footprint.reference_designator != reference {
                changes.push((footprint.reference_designator.clone(), reference.clone()));
                footprint.reference_designator = reference;
            }
        }
    }
    changes.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Footprint;
    use core::Point;

    fn footprint(reference: &str, x: f64, y: f64) -> Footprint {
        Footprint {
            id: Uuid::new_v4(),
            reference_designator: reference.to_string(),
            position: Point::new(x, y),
            ..Footprint::default()
        }
    }

    #[test]
    fn reannotates_groups_by_row_and_column_order() {
        let mut design = PcbDesign::default();
        design.footprints = vec![
            footprint("R5", 20.0, 0.0),
            footprint("R2", 0.0, 0.0),
            footprint("C9", 20.0, 20.0),
            footprint("R8", 0.0, 20.0),
            footprint("C1", 0.0, 20.4),
        ];
        let changes = reannotate_geographically(&mut design, Default::default());
        // Row-major: R at (0,0) -> R1, (20,0) -> R2, (0,20) -> R3.
        // C at (0,20.5) -> C1 (unchanged), (20,20) -> C2.
        let references: Vec<&str> =
            design.footprints.iter().map(|part| part.reference_designator.as_str()).collect();
        assert_eq!(references, vec!["R2", "R1", "C2", "R3", "C1"]);
        assert_eq!(
            changes,
            vec![
                ("C9".to_string(), "C2".to_string()),
                ("R2".to_string(), "R1".to_string()),
                ("R5".to_string(), "R2".to_string()),
                ("R8".to_string(), "R3".to_string()),
            ]
        );

        // Column-major: X first, then Y.
        let changes = reannotate_geographically(
            &mut design,
            GeographicReannotationOptions { row_major: false, start_number: 10, grid: 2.0 },
        );
        let references: Vec<&str> =
            design.footprints.iter().map(|part| part.reference_designator.as_str()).collect();
        assert_eq!(references, vec!["R12", "R10", "C11", "R11", "C10"]);
        assert_eq!(changes.len(), 5);
    }

    #[test]
    fn reannotation_is_stable_without_changes() {
        let mut design = PcbDesign::default();
        design.footprints =
            vec![footprint("R1", 0.0, 0.0), footprint("R2", 10.0, 0.0), footprint("R3", 0.0, 10.0)];
        let changes = reannotate_geographically(&mut design, Default::default());
        assert!(changes.is_empty());
        assert_eq!(reference_prefix("TP3"), "TP");
        assert_eq!(reference_prefix("7"), "U");
    }
}
