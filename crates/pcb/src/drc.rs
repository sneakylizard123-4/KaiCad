//! Deterministic design-rule checking for PCB designs.
//!
//! Checks are pure functions of a [`PcbDesign`] and [`DrcRules`]: the same
//! input always produces the same report, byte for byte, because violations
//! are sorted by rule id and object ids. Non-finite geometry is reported by
//! the rules rather than silently skipped, and no rule panics on degenerate
//! input. Limits live on the design and are validated before use; an invalid
//! set is reported as a `drc-rules` error and the defaults are applied.

use std::cmp::Ordering;

use uuid::Uuid;

use crate::board::{
    polygon_contains, polygon_distance, polygon_distance_to_path, polygon_distance_to_point,
};
use crate::{BoardArc, PadCopper, PcbDesign, Track, Via, sample_arc};

/// Minimum copper dimensions enforced by the built-in rules.
///
/// Limits are stored on [`PcbDesign::rules`](crate::PcbDesign::rules) and are
/// serialized with the design. Every limit must be finite and greater than
/// zero; [`DrcRules::validate`] checks this, and [`run_drc`] reports an invalid
/// set as a `drc-rules` error and falls back to the defaults.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DrcRules {
    /// Minimum acceptable copper width in millimetres.
    #[serde(default = "default_min_track_width")]
    pub min_track_width: f64,
    /// Minimum copper-to-copper gap in millimetres.
    #[serde(default = "default_clearance")]
    pub clearance: f64,
    /// Minimum annular ring around a via in millimetres.
    #[serde(default = "default_min_annular_ring")]
    pub min_annular_ring: f64,
    /// Minimum finished via drill diameter in millimetres.
    #[serde(default = "default_min_via_drill")]
    pub min_via_drill: f64,
}

fn default_min_track_width() -> f64 {
    0.15
}

fn default_clearance() -> f64 {
    0.2
}

fn default_min_annular_ring() -> f64 {
    0.05
}

fn default_min_via_drill() -> f64 {
    0.2
}

impl Default for DrcRules {
    fn default() -> Self {
        Self {
            min_track_width: default_min_track_width(),
            clearance: default_clearance(),
            min_annular_ring: default_min_annular_ring(),
            min_via_drill: default_min_via_drill(),
        }
    }
}

impl DrcRules {
    /// Check that every limit is finite and greater than zero.
    pub fn validate(&self) -> Result<(), DrcRulesError> {
        for (field, value) in [
            ("min_track_width", self.min_track_width),
            ("clearance", self.clearance),
            ("min_annular_ring", self.min_annular_ring),
            ("min_via_drill", self.min_via_drill),
        ] {
            if !value.is_finite() || value <= 0.0 {
                return Err(DrcRulesError { field });
            }
        }
        Ok(())
    }
}

/// A [`DrcRules`] limit that is not finite and greater than zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrcRulesError {
    /// Name of the offending limit, for example `clearance`.
    pub field: &'static str,
}

impl std::fmt::Display for DrcRulesError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "DRC limit `{}` must be finite and greater than zero", self.field)
    }
}

impl std::error::Error for DrcRulesError {}

/// How serious a [`DrcViolation`] is.
///
/// `Warning` sorts before `Error`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DrcSeverity {
    /// Something is close to a limit but the design may still be usable.
    Warning,
    /// The design is invalid until the problem is fixed.
    Error,
}

/// One finding from a design-rule check.
#[derive(Debug, Clone, PartialEq)]
pub struct DrcViolation {
    /// Stable rule identifier, for example `clearance`.
    pub rule_id: String,
    pub severity: DrcSeverity,
    /// Human-readable description of the problem.
    pub message: String,
    /// Ids of the objects involved, in a deterministic order.
    pub objects: Vec<Uuid>,
    /// Board location most representative of the problem, when there is one.
    pub location: Option<core::Point>,
}

/// The result of running every built-in rule.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DrcReport {
    pub violations: Vec<DrcViolation>,
}

impl DrcReport {
    /// True when there are no [`DrcSeverity::Error`] violations.
    pub fn is_valid(&self) -> bool {
        !self.violations.iter().any(|violation| violation.severity == DrcSeverity::Error)
    }

    /// Count of violations with the given severity.
    pub fn count(&self, severity: DrcSeverity) -> usize {
        self.violations.iter().filter(|violation| violation.severity == severity).count()
    }
}

/// Run every built-in rule on `design`.
///
/// The report contains at most one violation per offending object or pair.
/// Track clearance is measured edge to edge on the same copper layer between
/// tracks on different nets, and every unordered pair is reported once. An
/// outline with fewer than three points disables the board-containment rules,
/// and an empty stackup means layer order is unknown, so via spans only need
/// distinct, existing copper layers. An invalid [`DrcRules`] set adds one
/// `drc-rules` error and the checks run with [`DrcRules::default`].
pub fn run_drc(design: &PcbDesign, rules: &DrcRules) -> DrcReport {
    let mut violations = Vec::new();
    let active_rules = match rules.validate() {
        Ok(()) => rules.clone(),
        Err(error) => {
            push(
                &mut violations,
                "drc-rules",
                DrcSeverity::Error,
                error.to_string(),
                Vec::new(),
                None,
            );
            DrcRules::default()
        }
    };
    let rules = &active_rules;

    check_board_constraints(design, &mut violations);

    for track in &design.tracks {
        check_track_width(design, track, rules, &mut violations);
        check_track_layer(design, track, &mut violations);
        check_track_path(track, &mut violations);
        check_track_outside(design, track, &mut violations);
    }

    for arc in &design.arcs {
        check_arc_width(design, arc, rules, &mut violations);
        check_arc_layer(design, arc, &mut violations);
        check_arc_outside(design, arc, &mut violations);
    }

    for via in &design.vias {
        check_via_outside(design, via, &mut violations);
        check_via_span(design, via, &mut violations);
        check_via_drill(design, via, rules, &mut violations);
    }

    let pads = design.pad_copper();
    for pad in &pads {
        check_pad_size(pad, &mut violations);
        check_pad_rotation(pad, &mut violations);
        check_pad_outside(design, pad, &mut violations);
    }

    check_clearance(design, rules, &pads, &mut violations);
    check_zones(design, rules, &pads, &mut violations);
    check_differential_pairs(design, &mut violations);

    violations.sort_by(|left, right| {
        left.rule_id
            .cmp(&right.rule_id)
            .then_with(|| compare_objects(&left.objects, &right.objects))
    });

    DrcReport { violations }
}

/// Whether `layer` is defined and made of copper.
fn is_copper(design: &PcbDesign, layer: u16) -> bool {
    design.layers.iter().any(|candidate| candidate.id == layer && candidate.is_copper())
}

/// Compare object id lists by their string form.
fn compare_objects(left: &[Uuid], right: &[Uuid]) -> Ordering {
    left.iter().map(Uuid::to_string).cmp(right.iter().map(Uuid::to_string))
}

/// Represent a finite point, or `None` when it cannot be placed on the board.
fn finite_location(point: &core::Point) -> Option<core::Point> {
    if point.x.is_finite() && point.y.is_finite() { Some(*point) } else { None }
}

fn push(
    violations: &mut Vec<DrcViolation>,
    rule_id: &str,
    severity: DrcSeverity,
    message: String,
    objects: Vec<Uuid>,
    location: Option<core::Point>,
) {
    violations.push(DrcViolation {
        rule_id: rule_id.to_string(),
        severity,
        message,
        objects,
        location,
    });
}

fn check_track_width(
    design: &PcbDesign,
    track: &Track,
    rules: &DrcRules,
    violations: &mut Vec<DrcViolation>,
) {
    let location = track.path.first().and_then(finite_location);
    let minimum = design.effective_min_track_width(rules, track.net_id, track.layer);

    if !track.width.is_finite() {
        push(
            violations,
            "track-width",
            DrcSeverity::Error,
            format!("track {} has non-finite width {}", track.id, track.width),
            vec![track.id],
            location,
        );
    } else if track.width <= 0.0 {
        push(
            violations,
            "track-width",
            DrcSeverity::Error,
            format!("track {} has non-positive width {} mm", track.id, track.width),
            vec![track.id],
            location,
        );
    } else if track.width < minimum {
        push(
            violations,
            "track-width",
            DrcSeverity::Warning,
            format!(
                "track {} width {} mm is below the minimum {} mm",
                track.id, track.width, minimum
            ),
            vec![track.id],
            location,
        );
    }
}

fn check_track_layer(design: &PcbDesign, track: &Track, violations: &mut Vec<DrcViolation>) {
    let location = track.path.first().and_then(finite_location);
    let message = match design.layers.iter().find(|layer| layer.id == track.layer) {
        None => format!("track {} uses layer {} which does not exist", track.id, track.layer),
        Some(layer) if !layer.is_copper() => {
            format!("track {} uses non-copper layer {} ({:?})", track.id, layer.id, layer.name)
        }
        Some(_) => return,
    };

    push(violations, "track-layer", DrcSeverity::Error, message, vec![track.id], location);
}

fn check_track_path(track: &Track, violations: &mut Vec<DrcViolation>) {
    if track.path.len() < 2 {
        push(
            violations,
            "track-path",
            DrcSeverity::Error,
            format!("track {} has fewer than two path points", track.id),
            vec![track.id],
            track.path.first().and_then(finite_location),
        );
    } else if track.path.iter().any(|point| !point.x.is_finite() || !point.y.is_finite()) {
        push(
            violations,
            "track-path",
            DrcSeverity::Error,
            format!("track {} has a non-finite path coordinate", track.id),
            vec![track.id],
            None,
        );
    }
}

fn check_track_outside(design: &PcbDesign, track: &Track, violations: &mut Vec<DrcViolation>) {
    if design.outline.points.len() < 3 {
        return;
    }

    if let Some(point) = track.path.iter().find(|point| !design.outline.contains_point(point)) {
        push(
            violations,
            "track-outside-board",
            DrcSeverity::Error,
            format!("track {} leaves the board outline", track.id),
            vec![track.id],
            finite_location(point),
        );
    }
}

fn arc_path(arc: &BoardArc) -> Vec<core::Point> {
    sample_arc(arc.start, arc.mid, arc.end, 32)
}

fn check_arc_width(
    design: &PcbDesign,
    arc: &BoardArc,
    rules: &DrcRules,
    violations: &mut Vec<DrcViolation>,
) {
    let location = finite_location(&arc.start);
    let minimum = design.effective_min_track_width(rules, arc.net_id, arc.layer);

    if !arc.width.is_finite() || arc.width <= 0.0 {
        push(
            violations,
            "track-width",
            DrcSeverity::Error,
            format!("arc {} has non-positive width {}", arc.id, arc.width),
            vec![arc.id],
            location,
        );
    } else if arc.width < minimum {
        push(
            violations,
            "track-width",
            DrcSeverity::Warning,
            format!("arc {} width {} mm is below the minimum {} mm", arc.id, arc.width, minimum),
            vec![arc.id],
            location,
        );
    }
}

fn check_arc_layer(design: &PcbDesign, arc: &BoardArc, violations: &mut Vec<DrcViolation>) {
    let location = finite_location(&arc.start);
    let message = match design.layers.iter().find(|layer| layer.id == arc.layer) {
        None => format!("arc {} uses layer {} which does not exist", arc.id, arc.layer),
        Some(layer) if !layer.is_copper() => {
            format!("arc {} uses non-copper layer {} ({:?})", arc.id, layer.id, layer.name)
        }
        Some(_) => return,
    };

    push(violations, "track-layer", DrcSeverity::Error, message, vec![arc.id], location);
}

fn check_arc_outside(design: &PcbDesign, arc: &BoardArc, violations: &mut Vec<DrcViolation>) {
    if design.outline.points.len() < 3 {
        return;
    }
    let path = arc_path(arc);
    if let Some(point) = path.iter().find(|point| !design.outline.contains_point(point)) {
        push(
            violations,
            "track-outside-board",
            DrcSeverity::Error,
            format!("arc {} leaves the board outline", arc.id),
            vec![arc.id],
            finite_location(point),
        );
    }
}

fn check_via_outside(design: &PcbDesign, via: &Via, violations: &mut Vec<DrcViolation>) {
    if design.outline.points.len() < 3 {
        return;
    }

    if !design.outline.contains_point(&via.position) {
        push(
            violations,
            "via-outside-board",
            DrcSeverity::Error,
            format!("via {} lies outside the board outline", via.id),
            vec![via.id],
            finite_location(&via.position),
        );
    }
}

fn check_via_span(design: &PcbDesign, via: &Via, violations: &mut Vec<DrcViolation>) {
    let location = finite_location(&via.position);

    if via.layer_start == via.layer_end {
        push(
            violations,
            "via-span",
            DrcSeverity::Error,
            format!(
                "via {} starts and ends on layer {}, so it connects nothing",
                via.id, via.layer_start
            ),
            vec![via.id],
            location,
        );
        return;
    }

    if !is_copper(design, via.layer_start) || !is_copper(design, via.layer_end) {
        push(
            violations,
            "via-span",
            DrcSeverity::Error,
            format!(
                "via {} connects layers {} and {}, which are missing or not copper",
                via.id, via.layer_start, via.layer_end
            ),
            vec![via.id],
            location,
        );
    }
}

fn check_pad_rotation(pad: &PadCopper, violations: &mut Vec<DrcViolation>) {
    if pad.has_valid_rotation() {
        return;
    }

    push(
        violations,
        "pad-rotation",
        DrcSeverity::Error,
        format!("pad {} has non-finite rotation {}", pad.id, pad.rotation),
        vec![pad.id],
        finite_location(&pad.center),
    );
}

fn check_via_drill(
    design: &PcbDesign,
    via: &Via,
    rules: &DrcRules,
    violations: &mut Vec<DrcViolation>,
) {
    let location = finite_location(&via.position);
    let min_drill = design.effective_min_via_drill(rules, via.net_id);
    let min_ring = design.effective_min_annular_ring(rules, via.net_id);

    if !via.diameter.is_finite() || !via.drill.is_finite() {
        push(
            violations,
            "via-drill",
            DrcSeverity::Error,
            format!(
                "via {} has a non-finite drill {} or diameter {}",
                via.id, via.drill, via.diameter
            ),
            vec![via.id],
            location,
        );
    } else if via.diameter <= 0.0 {
        push(
            violations,
            "via-drill",
            DrcSeverity::Error,
            format!("via {} has non-positive diameter {} mm", via.id, via.diameter),
            vec![via.id],
            location,
        );
    } else if via.drill <= 0.0 {
        push(
            violations,
            "via-drill",
            DrcSeverity::Error,
            format!("via {} has non-positive drill {} mm", via.id, via.drill),
            vec![via.id],
            location,
        );
    } else if via.drill >= via.diameter {
        push(
            violations,
            "via-drill",
            DrcSeverity::Error,
            format!(
                "via {} drill {} mm is not smaller than its diameter {} mm",
                via.id, via.drill, via.diameter
            ),
            vec![via.id],
            location,
        );
    } else if via.drill < min_drill {
        push(
            violations,
            "via-drill",
            DrcSeverity::Error,
            format!("via {} drill {} mm is below the minimum {} mm", via.id, via.drill, min_drill),
            vec![via.id],
            location,
        );
    } else {
        let ring = (via.diameter - via.drill) / 2.0;
        if ring + 1e-9 < min_ring {
            push(
                violations,
                "via-drill",
                DrcSeverity::Warning,
                format!("via {} annular ring {:.3} mm is below {:.3} mm", via.id, ring, min_ring),
                vec![via.id],
                location,
            );
        }
    }
}

fn check_pad_size(pad: &PadCopper, violations: &mut Vec<DrcViolation>) {
    if pad.has_valid_size() {
        return;
    }

    push(
        violations,
        "pad-size",
        DrcSeverity::Error,
        format!("pad {} has invalid size {} x {} mm", pad.id, pad.width, pad.height),
        vec![pad.id],
        finite_location(&pad.center),
    );
}

fn check_pad_outside(design: &PcbDesign, pad: &PadCopper, violations: &mut Vec<DrcViolation>) {
    if design.outline.points.len() < 3 || !pad.has_valid_size() || !pad.has_valid_rotation() {
        return;
    }

    let corners =
        if pad.outline.is_empty() { pad.rect.corners().to_vec() } else { pad.outline.clone() };
    if corners.iter().any(|corner| !design.outline.contains_point(corner)) {
        push(
            violations,
            "pad-outside-board",
            DrcSeverity::Error,
            format!("pad {} extends outside the board outline", pad.id),
            vec![pad.id],
            finite_location(&pad.center),
        );
    }
}

fn check_clearance(
    design: &PcbDesign,
    rules: &DrcRules,
    pads: &[PadCopper],
    violations: &mut Vec<DrcViolation>,
) {
    for left in 0..design.tracks.len() {
        for right in left + 1..design.tracks.len() {
            let first = &design.tracks[left];
            let second = &design.tracks[right];

            if first.layer != second.layer || !is_copper(design, first.layer) {
                continue;
            }

            if first.net_id == second.net_id {
                continue;
            }

            if !first.width.is_finite() || !second.width.is_finite() {
                continue;
            }

            let distance = path_distance(&first.path, &second.path);
            if !distance.is_finite() {
                continue;
            }

            let clearance = design.effective_clearance(
                rules,
                Some(first.net_id),
                Some(second.net_id),
                Some(first.layer),
            );
            let gap = distance - first.width / 2.0 - second.width / 2.0;
            if gap >= clearance {
                continue;
            }

            let objects = pair_objects(first.id, second.id);
            push(
                violations,
                "clearance",
                DrcSeverity::Error,
                format!(
                    "tracks {} and {} on layer {} are {:.3} mm apart, below the {} mm clearance",
                    objects[0], objects[1], first.layer, gap, clearance
                ),
                objects,
                None,
            );
        }
    }

    for arc in &design.arcs {
        if !is_copper(design, arc.layer) || !arc.width.is_finite() {
            continue;
        }
        let arc_path = arc_path(arc);
        for track in &design.tracks {
            if track.layer != arc.layer || !track.width.is_finite() || track.net_id == arc.net_id {
                continue;
            }
            let distance = path_distance(&arc_path, &track.path);
            if !distance.is_finite() {
                continue;
            }
            let clearance = design.effective_clearance(
                rules,
                Some(arc.net_id),
                Some(track.net_id),
                Some(arc.layer),
            );
            let gap = distance - arc.width / 2.0 - track.width / 2.0;
            if gap >= clearance {
                continue;
            }
            let objects = pair_objects(arc.id, track.id);
            push(
                violations,
                "clearance",
                DrcSeverity::Error,
                format!(
                    "arc {} and track {} on layer {} are {:.3} mm apart, below the {} mm clearance",
                    objects[0], objects[1], arc.layer, gap, clearance
                ),
                objects,
                None,
            );
        }
        for via in &design.vias {
            if !design.via_covers_layer(via, arc.layer)
                || !via.diameter.is_finite()
                || via.net_id == Some(arc.net_id)
            {
                continue;
            }
            let distance = path_point_distance(&arc_path, &via.position);
            if !distance.is_finite() {
                continue;
            }
            let clearance =
                design.effective_clearance(rules, Some(arc.net_id), via.net_id, Some(arc.layer));
            let gap = distance - arc.width / 2.0 - via.diameter / 2.0;
            if gap >= clearance {
                continue;
            }
            let objects = pair_objects(arc.id, via.id);
            push(
                violations,
                "clearance",
                DrcSeverity::Error,
                format!(
                    "arc {} and via {} on layer {} are {:.3} mm apart, below the {} mm clearance",
                    objects[0], objects[1], arc.layer, gap, clearance
                ),
                objects,
                None,
            );
        }
        for pad in pads {
            if !pad.layers.contains(&arc.layer)
                || !pad.has_valid_size()
                || pad.net_id == Some(arc.net_id)
            {
                continue;
            }
            let distance = polygon_distance_to_path(&pad.outline, &arc_path);
            if !distance.is_finite() {
                continue;
            }
            let clearance =
                design.effective_clearance(rules, pad.net_id, Some(arc.net_id), Some(arc.layer));
            let gap = distance - arc.width / 2.0;
            if gap >= clearance {
                continue;
            }
            let objects = pair_objects(pad.id, arc.id);
            push(
                violations,
                "clearance",
                DrcSeverity::Error,
                format!(
                    "pad {} and arc {} on layer {} are {:.3} mm apart, below the {} mm clearance",
                    objects[0], objects[1], arc.layer, gap, clearance
                ),
                objects,
                None,
            );
        }
    }

    for left in 0..design.arcs.len() {
        for right in left + 1..design.arcs.len() {
            let first = &design.arcs[left];
            let second = &design.arcs[right];
            if first.layer != second.layer
                || first.net_id == second.net_id
                || !first.width.is_finite()
                || !second.width.is_finite()
            {
                continue;
            }
            let first_path = arc_path(first);
            let second_path = arc_path(second);
            let distance = path_distance(&first_path, &second_path);
            if !distance.is_finite() {
                continue;
            }
            let clearance = design.effective_clearance(
                rules,
                Some(first.net_id),
                Some(second.net_id),
                Some(first.layer),
            );
            let gap = distance - first.width / 2.0 - second.width / 2.0;
            if gap >= clearance {
                continue;
            }
            let objects = pair_objects(first.id, second.id);
            push(
                violations,
                "clearance",
                DrcSeverity::Error,
                format!(
                    "arcs {} and {} on layer {} are {:.3} mm apart, below the {} mm clearance",
                    objects[0], objects[1], first.layer, gap, clearance
                ),
                objects,
                None,
            );
        }
    }

    for track in &design.tracks {
        if !is_copper(design, track.layer) || !track.width.is_finite() {
            continue;
        }

        for via in &design.vias {
            if !design.via_covers_layer(via, track.layer)
                || !via.diameter.is_finite()
                || via.net_id == Some(track.net_id)
            {
                continue;
            }

            let distance = path_point_distance(&track.path, &via.position);
            if !distance.is_finite() {
                continue;
            }

            let clearance = design.effective_clearance(
                rules,
                Some(track.net_id),
                via.net_id,
                Some(track.layer),
            );
            let gap = distance - track.width / 2.0 - via.diameter / 2.0;
            if gap >= clearance {
                continue;
            }

            let objects = pair_objects(track.id, via.id);
            push(
                violations,
                "clearance",
                DrcSeverity::Error,
                format!(
                    "track {} and via {} on layer {} are {:.3} mm apart, below the {} mm clearance",
                    objects[0], objects[1], track.layer, gap, clearance
                ),
                objects,
                None,
            );
        }
    }

    for pad in pads {
        if !pad.has_valid_size() || pad.layers.is_empty() {
            continue;
        }

        for track in &design.tracks {
            if !pad.layers.contains(&track.layer)
                || !track.width.is_finite()
                || pad.net_id == Some(track.net_id)
            {
                continue;
            }

            let distance = polygon_distance_to_path(&pad.outline, &track.path);
            if !distance.is_finite() {
                continue;
            }

            let clearance = design.effective_clearance(
                rules,
                pad.net_id,
                Some(track.net_id),
                Some(track.layer),
            );
            let gap = distance - track.width / 2.0;
            if gap >= clearance {
                continue;
            }

            let objects = pair_objects(pad.id, track.id);
            push(
                violations,
                "clearance",
                DrcSeverity::Error,
                format!(
                    "pad {} and track {} on layer {} are {:.3} mm apart, below the {} mm clearance",
                    objects[0], objects[1], track.layer, gap, clearance
                ),
                objects,
                None,
            );
        }

        for via in &design.vias {
            if !via.diameter.is_finite() || (pad.net_id.is_some() && pad.net_id == via.net_id) {
                continue;
            }

            let Some(layer) =
                pad.layers.iter().copied().find(|layer| design.via_covers_layer(via, *layer))
            else {
                continue;
            };

            let distance = polygon_distance_to_point(&pad.outline, &via.position);
            if !distance.is_finite() {
                continue;
            }

            let clearance = design.effective_clearance(rules, pad.net_id, via.net_id, Some(layer));
            let gap = distance - via.diameter / 2.0;
            if gap >= clearance {
                continue;
            }

            let objects = pair_objects(pad.id, via.id);
            push(
                violations,
                "clearance",
                DrcSeverity::Error,
                format!(
                    "pad {} and via {} on layer {} are {:.3} mm apart, below the {} mm clearance",
                    objects[0], objects[1], layer, gap, clearance
                ),
                objects,
                None,
            );
        }
    }

    for left in 0..pads.len() {
        for right in left + 1..pads.len() {
            let first = &pads[left];
            let second = &pads[right];

            if first.footprint_index == second.footprint_index
                || !first.has_valid_size()
                || !second.has_valid_size()
                || first.layers.is_empty()
                || second.layers.is_empty()
                || (first.net_id.is_some() && first.net_id == second.net_id)
            {
                continue;
            }

            let Some(layer) =
                first.layers.iter().copied().find(|layer| second.layers.contains(layer))
            else {
                continue;
            };

            let clearance =
                design.effective_clearance(rules, first.net_id, second.net_id, Some(layer));
            let distance = polygon_distance(&first.outline, &second.outline);
            if !distance.is_finite() || distance >= clearance {
                continue;
            }

            let objects = pair_objects(first.id, second.id);
            push(
                violations,
                "clearance",
                DrcSeverity::Error,
                format!(
                    "pads {} and {} on layer {} are {:.3} mm apart, below the {} mm clearance",
                    objects[0], objects[1], layer, distance, clearance
                ),
                objects,
                None,
            );
        }
    }
}

/// Check copper-zone clearances and rule-area keepouts.
fn check_zones(
    design: &PcbDesign,
    rules: &DrcRules,
    pads: &[PadCopper],
    violations: &mut Vec<DrcViolation>,
) {
    for zone in &design.zones {
        if zone.polygons.is_empty() && zone.fills.is_empty() {
            continue;
        }
        if let Some(keepout) = &zone.keepout {
            if !zone.polygons.is_empty() {
                check_keepout(design, zone, keepout, pads, violations);
            }
            continue;
        }
        let Some(zone_net) = zone.net_id else {
            continue;
        };

        for layer in &zone.layers {
            for polygon in zone.filled_polygons(*layer) {
                for track in &design.tracks {
                    if track.layer != *layer || track.net_id == zone_net || !track.width.is_finite()
                    {
                        continue;
                    }
                    let clearance = design.effective_clearance(
                        rules,
                        Some(zone_net),
                        Some(track.net_id),
                        Some(*layer),
                    );
                    let distance = polygon_distance_to_path(polygon, &track.path);
                    let gap = distance - track.width / 2.0;
                    if !gap.is_finite() || gap >= clearance {
                        continue;
                    }
                    let objects = pair_objects(zone.id, track.id);
                    push(
                        violations,
                        "zone-clearance",
                        DrcSeverity::Error,
                        format!(
                            "zone {} and track {} on layer {} are {:.3} mm apart, below the {} mm clearance",
                            objects[0], objects[1], layer, gap, clearance
                        ),
                        objects,
                        None,
                    );
                }
                for arc in &design.arcs {
                    if arc.layer != *layer || arc.net_id == zone_net || !arc.width.is_finite() {
                        continue;
                    }
                    let clearance = design.effective_clearance(
                        rules,
                        Some(zone_net),
                        Some(arc.net_id),
                        Some(*layer),
                    );
                    let path = arc_path(arc);
                    let distance = polygon_distance_to_path(polygon, &path);
                    let gap = distance - arc.width / 2.0;
                    if !gap.is_finite() || gap >= clearance {
                        continue;
                    }
                    let objects = pair_objects(zone.id, arc.id);
                    push(
                        violations,
                        "zone-clearance",
                        DrcSeverity::Error,
                        format!(
                            "zone {} and arc {} on layer {} are {:.3} mm apart, below the {} mm clearance",
                            objects[0], objects[1], layer, gap, clearance
                        ),
                        objects,
                        None,
                    );
                }
                for via in &design.vias {
                    if !design.via_covers_layer(via, *layer)
                        || via.net_id == Some(zone_net)
                        || !via.diameter.is_finite()
                    {
                        continue;
                    }
                    let clearance =
                        design.effective_clearance(rules, Some(zone_net), via.net_id, Some(*layer));
                    let distance = polygon_distance_to_point(polygon, &via.position);
                    let gap = distance - via.diameter / 2.0;
                    if !gap.is_finite() || gap >= clearance {
                        continue;
                    }
                    let objects = pair_objects(zone.id, via.id);
                    push(
                        violations,
                        "zone-clearance",
                        DrcSeverity::Error,
                        format!(
                            "zone {} and via {} on layer {} are {:.3} mm apart, below the {} mm clearance",
                            objects[0], objects[1], layer, gap, clearance
                        ),
                        objects,
                        None,
                    );
                }
                for pad in pads {
                    if !pad.layers.contains(layer)
                        || pad.net_id == Some(zone_net)
                        || pad.outline.is_empty()
                    {
                        continue;
                    }
                    let clearance =
                        design.effective_clearance(rules, Some(zone_net), pad.net_id, Some(*layer));
                    let gap = polygon_distance(polygon, &pad.outline);
                    if !gap.is_finite() || gap >= clearance {
                        continue;
                    }
                    let objects = pair_objects(zone.id, pad.id);
                    push(
                        violations,
                        "zone-clearance",
                        DrcSeverity::Error,
                        format!(
                            "zone {} and pad {} on layer {} are {:.3} mm apart, below the {} mm clearance",
                            objects[0], objects[1], layer, gap, clearance
                        ),
                        objects,
                        None,
                    );
                }
            }
        }
    }
}

fn check_keepout(
    design: &PcbDesign,
    zone: &crate::BoardZone,
    keepout: &crate::ZoneKeepout,
    pads: &[PadCopper],
    violations: &mut Vec<DrcViolation>,
) {
    for polygon in &zone.polygons {
        if keepout.tracks {
            for track in &design.tracks {
                if !zone.layers.contains(&track.layer)
                    || !track.width.is_finite()
                    || polygon_distance_to_path(polygon, &track.path) > track.width / 2.0 + 1e-9
                {
                    continue;
                }
                let objects = pair_objects(zone.id, track.id);
                push(
                    violations,
                    "zone-keepout",
                    DrcSeverity::Error,
                    format!("track {} enters keepout zone {}", objects[1], objects[0]),
                    objects,
                    track.path.first().and_then(finite_location),
                );
            }
            for arc in &design.arcs {
                if !zone.layers.contains(&arc.layer) || !arc.width.is_finite() {
                    continue;
                }
                let path = arc_path(arc);
                if polygon_distance_to_path(polygon, &path) > arc.width / 2.0 + 1e-9 {
                    continue;
                }
                let objects = pair_objects(zone.id, arc.id);
                push(
                    violations,
                    "zone-keepout",
                    DrcSeverity::Error,
                    format!("arc {} enters keepout zone {}", objects[1], objects[0]),
                    objects,
                    finite_location(&arc.start),
                );
            }
        }
        if keepout.vias {
            for via in &design.vias {
                if !zone.layers.iter().any(|layer| design.via_covers_layer(via, *layer))
                    || !via.diameter.is_finite()
                    || polygon_distance_to_point(polygon, &via.position) > via.diameter / 2.0 + 1e-9
                {
                    continue;
                }
                let objects = pair_objects(zone.id, via.id);
                push(
                    violations,
                    "zone-keepout",
                    DrcSeverity::Error,
                    format!("via {} enters keepout zone {}", objects[1], objects[0]),
                    objects,
                    finite_location(&via.position),
                );
            }
        }
        if keepout.pads {
            for pad in pads {
                if !pad.layers.iter().any(|layer| zone.layers.contains(layer))
                    || pad.outline.is_empty()
                    || polygon_distance(polygon, &pad.outline) > 1e-9
                {
                    continue;
                }
                let objects = pair_objects(zone.id, pad.id);
                push(
                    violations,
                    "zone-keepout",
                    DrcSeverity::Error,
                    format!("pad {} enters keepout zone {}", objects[1], objects[0]),
                    objects,
                    finite_location(&pad.center),
                );
            }
        }
        if keepout.footprints {
            for footprint in &design.footprints {
                if !polygon_contains(polygon, &footprint.position) {
                    continue;
                }
                let id = Uuid::new_v5(
                    &Uuid::NAMESPACE_OID,
                    format!("footprint|{}", footprint.reference_designator).as_bytes(),
                );
                let objects = pair_objects(zone.id, id);
                push(
                    violations,
                    "zone-keepout",
                    DrcSeverity::Error,
                    format!(
                        "footprint {} enters keepout zone {}",
                        footprint.reference_designator, objects[0]
                    ),
                    objects,
                    finite_location(&footprint.position),
                );
            }
        }
        if keepout.copper_pour {
            for other in &design.zones {
                if other.id == zone.id || other.keepout.is_some() {
                    continue;
                }
                let overlap = zone.layers.iter().any(|layer| {
                    other
                        .filled_polygons(*layer)
                        .any(|fill| polygon_distance(polygon, fill) <= 1e-9)
                });
                if !overlap {
                    continue;
                }
                let objects = pair_objects(zone.id, other.id);
                push(
                    violations,
                    "zone-keepout",
                    DrcSeverity::Error,
                    format!("zone {} enters keepout zone {}", objects[1], objects[0]),
                    objects,
                    None,
                );
            }
        }
    }
}

/// Check stored net class, custom rule and differential pair definitions.
fn check_board_constraints(design: &PcbDesign, violations: &mut Vec<DrcViolation>) {
    for message in design.constraint_issues() {
        push(violations, "rule-setup", DrcSeverity::Error, message, Vec::new(), None);
    }
}

fn sampled_length(path: &[core::Point]) -> f64 {
    path.windows(2)
        .map(|pair| pair[0].distance_to(&pair[1]))
        .filter(|length| length.is_finite())
        .sum()
}

fn check_differential_pairs(design: &PcbDesign, violations: &mut Vec<DrcViolation>) {
    let mut seen_names = std::collections::HashSet::new();
    let mut seen_nets = std::collections::HashSet::new();
    for pair in &design.differential_pairs {
        let name = pair.name.trim();
        let valid = !name.is_empty()
            && name.chars().count() <= 128
            && !name.chars().any(|character| character.is_control())
            && pair.positive_net != pair.negative_net
            && pair.width.is_finite()
            && pair.width > 0.0
            && pair.gap.is_finite()
            && pair.gap > 0.0
            && pair.max_length_delta.is_none_or(|limit| limit.is_finite() && limit > 0.0)
            && design.nets.iter().any(|net| net.id == pair.positive_net)
            && design.nets.iter().any(|net| net.id == pair.negative_net)
            && seen_names.insert(name.to_string())
            && seen_nets.insert(pair.positive_net)
            && seen_nets.insert(pair.negative_net);
        if !valid {
            continue;
        }

        // Positive-to-negative copper closer than the pair gap.
        for positive_track in design.tracks.iter().filter(|track| track.net_id == pair.positive_net)
        {
            if !positive_track.width.is_finite() {
                continue;
            }
            for negative_track in
                design.tracks.iter().filter(|track| track.net_id == pair.negative_net)
            {
                if negative_track.layer != positive_track.layer
                    || !negative_track.width.is_finite()
                    || !is_copper(design, positive_track.layer)
                {
                    continue;
                }
                let distance = path_distance(&positive_track.path, &negative_track.path);
                if !distance.is_finite() {
                    continue;
                }
                let gap = distance - positive_track.width / 2.0 - negative_track.width / 2.0;
                if gap >= pair.gap - 1e-6 {
                    continue;
                }
                let objects = pair_objects(positive_track.id, negative_track.id);
                push(
                    violations,
                    "diff-pair-gap",
                    DrcSeverity::Error,
                    format!(
                        "differential pair `{name}` tracks {} and {} on layer {} are {:.3} mm apart, below the {} mm pair gap",
                        objects[0], objects[1], positive_track.layer, gap, pair.gap
                    ),
                    objects,
                    positive_track.path.first().and_then(finite_location),
                );
            }
            for negative_arc in design.arcs.iter().filter(|arc| arc.net_id == pair.negative_net) {
                if negative_arc.layer != positive_track.layer
                    || !negative_arc.width.is_finite()
                    || !is_copper(design, positive_track.layer)
                {
                    continue;
                }
                let path = arc_path(negative_arc);
                let distance = path_distance(&positive_track.path, &path);
                if !distance.is_finite() {
                    continue;
                }
                let gap = distance - positive_track.width / 2.0 - negative_arc.width / 2.0;
                if gap >= pair.gap - 1e-6 {
                    continue;
                }
                let objects = pair_objects(positive_track.id, negative_arc.id);
                push(
                    violations,
                    "diff-pair-gap",
                    DrcSeverity::Error,
                    format!(
                        "differential pair `{name}` track {} and arc {} on layer {} are {:.3} mm apart, below the {} mm pair gap",
                        objects[0], objects[1], positive_track.layer, gap, pair.gap
                    ),
                    objects,
                    positive_track.path.first().and_then(finite_location),
                );
            }
        }
        for positive_arc in design.arcs.iter().filter(|arc| arc.net_id == pair.positive_net) {
            if !positive_arc.width.is_finite() {
                continue;
            }
            let positive_path = arc_path(positive_arc);
            for negative_track in
                design.tracks.iter().filter(|track| track.net_id == pair.negative_net)
            {
                if negative_track.layer != positive_arc.layer
                    || !negative_track.width.is_finite()
                    || !is_copper(design, positive_arc.layer)
                {
                    continue;
                }
                let distance = path_distance(&positive_path, &negative_track.path);
                if !distance.is_finite() {
                    continue;
                }
                let gap = distance - positive_arc.width / 2.0 - negative_track.width / 2.0;
                if gap >= pair.gap - 1e-6 {
                    continue;
                }
                let objects = pair_objects(positive_arc.id, negative_track.id);
                push(
                    violations,
                    "diff-pair-gap",
                    DrcSeverity::Error,
                    format!(
                        "differential pair `{name}` arc {} and track {} on layer {} are {:.3} mm apart, below the {} mm pair gap",
                        objects[0], objects[1], positive_arc.layer, gap, pair.gap
                    ),
                    objects,
                    finite_location(&positive_arc.start),
                );
            }
            for negative_arc in design.arcs.iter().filter(|arc| arc.net_id == pair.negative_net) {
                if negative_arc.layer != positive_arc.layer
                    || !negative_arc.width.is_finite()
                    || !is_copper(design, positive_arc.layer)
                {
                    continue;
                }
                let negative_path = arc_path(negative_arc);
                let distance = path_distance(&positive_path, &negative_path);
                if !distance.is_finite() {
                    continue;
                }
                let gap = distance - positive_arc.width / 2.0 - negative_arc.width / 2.0;
                if gap >= pair.gap - 1e-6 {
                    continue;
                }
                let objects = pair_objects(positive_arc.id, negative_arc.id);
                push(
                    violations,
                    "diff-pair-gap",
                    DrcSeverity::Error,
                    format!(
                        "differential pair `{name}` arcs {} and {} on layer {} are {:.3} mm apart, below the {} mm pair gap",
                        objects[0], objects[1], positive_arc.layer, gap, pair.gap
                    ),
                    objects,
                    finite_location(&positive_arc.start),
                );
            }
        }

        if let Some(limit) = pair.max_length_delta {
            let length_for = |net_id| {
                let tracks: f64 = design
                    .tracks
                    .iter()
                    .filter(|track| track.net_id == net_id)
                    .map(|track| sampled_length(&track.path))
                    .sum();
                let arcs: f64 = design
                    .arcs
                    .iter()
                    .filter(|arc| arc.net_id == net_id)
                    .map(|arc| sampled_length(&arc_path(arc)))
                    .sum();
                tracks + arcs
            };
            let delta = (length_for(pair.positive_net) - length_for(pair.negative_net)).abs();
            if delta.is_finite() && delta > limit + 1e-9 {
                let mut objects = vec![pair.positive_net, pair.negative_net];
                objects.sort_by_key(|id| id.to_string());
                push(
                    violations,
                    "diff-pair-length",
                    DrcSeverity::Warning,
                    format!(
                        "differential pair `{name}` length differs by {:.3} mm, above the {} mm limit",
                        delta, limit
                    ),
                    objects,
                    None,
                );
            }
        }
    }
}

/// Smallest distance between a path and a point.
fn path_point_distance(path: &[core::Point], point: &core::Point) -> f64 {
    if path.is_empty() {
        return f64::INFINITY;
    }
    if path.len() == 1 {
        return point.distance_to(&path[0]);
    }

    path.windows(2)
        .map(|window| point.distance_to_segment(&window[0], &window[1]))
        .fold(f64::INFINITY, f64::min)
}

fn pair_objects(first: Uuid, second: Uuid) -> Vec<Uuid> {
    let mut objects = vec![first, second];
    objects.sort_by_key(|id| id.to_string());
    objects
}

/// Smallest distance between two track paths, edge to edge before widths are
/// subtracted. Empty paths have no geometry and yield infinity.
fn path_distance(first: &[core::Point], second: &[core::Point]) -> f64 {
    if first.is_empty() || second.is_empty() {
        return f64::INFINITY;
    }

    let mut distance = f64::INFINITY;
    for first_edge in 0..edge_count(first) {
        let (first_start, first_end) = edge(first, first_edge);
        for second_edge in 0..edge_count(second) {
            let (second_start, second_end) = edge(second, second_edge);
            distance = distance.min(core::geometry::segment_distance(
                first_start,
                first_end,
                second_start,
                second_end,
            ));
        }
    }
    distance
}

/// Number of segments in a path; a single point is one zero-length segment.
fn edge_count(path: &[core::Point]) -> usize {
    path.len().max(2) - 1
}

/// Segment `index`; a single point yields a zero-length segment.
fn edge(path: &[core::Point], index: usize) -> (&core::Point, &core::Point) {
    if path.len() == 1 { (&path[0], &path[0]) } else { (&path[index], &path[index + 1]) }
}

#[cfg(test)]
mod tests {
    use super::{DrcReport, DrcRules, DrcSeverity, DrcViolation, run_drc};
    use crate::footprint::{Footprint, PadPosition, PadType};
    use crate::{BoardArc, BoardZone, PcbDesign, Track, Via, ZoneFill, ZoneKeepout};
    use core::{LayerKind, PcbLayer, PcbOutline, Point, Stackup};
    use uuid::Uuid;

    fn board(tracks: Vec<Track>, vias: Vec<Via>) -> PcbDesign {
        PcbDesign {
            outline: PcbOutline::rectangle(100.0, 80.0),
            layers: vec![
                PcbLayer::new(0, "F.Cu", LayerKind::Copper),
                PcbLayer::new(1, "B.Cu", LayerKind::Copper),
                PcbLayer::new(2, "F.SilkS", LayerKind::SilkScreen),
            ],
            stackup: Stackup { layers: vec![0, 1] },
            tracks,
            vias,
            ..PcbDesign::default()
        }
    }

    fn track(layer: u16, width: f64, path: Vec<Point>) -> Track {
        Track { id: Uuid::new_v4(), net_id: Uuid::new_v4(), layer, width, path }
    }

    fn via(start: u16, end: u16, position: Point) -> Via {
        Via { id: Uuid::new_v4(), position, layer_start: start, layer_end: end, ..Via::default() }
    }

    fn arc(layer: u16, width: f64, start: Point, mid: Point, end: Point) -> BoardArc {
        BoardArc {
            id: Uuid::new_v4(),
            net_id: Uuid::new_v4(),
            layer,
            width,
            start,
            mid,
            end,
            ..BoardArc::default()
        }
    }

    fn fill_zone(net_id: Option<Uuid>, points: Vec<Point>) -> BoardZone {
        BoardZone {
            id: Uuid::new_v4(),
            net_id,
            layers: vec![0],
            fills: vec![ZoneFill { points, ..ZoneFill::default() }],
            ..BoardZone::default()
        }
    }

    fn count_rule(report: &DrcReport, rule_id: &str) -> usize {
        report.violations.iter().filter(|violation| violation.rule_id == rule_id).count()
    }

    fn with_rule<'a>(report: &'a DrcReport, rule_id: &str) -> Vec<&'a DrcViolation> {
        report.violations.iter().filter(|violation| violation.rule_id == rule_id).collect()
    }

    fn pad(x: f64, y: f64, net_id: Option<Uuid>) -> PadPosition {
        PadPosition { x, y, pad_type: PadType::SurfaceMount, net_id, ..PadPosition::default() }
    }

    fn footprint(position: Point, pads: Vec<PadPosition>) -> Footprint {
        Footprint { position, pad_positions: pads, ..Footprint::default() }
    }

    #[test]
    fn track_width_rule_distinguishes_zero_thin_and_acceptable_widths() {
        let design = board(
            vec![
                track(0, 0.0, vec![Point::new(10.0, 10.0), Point::new(20.0, 10.0)]),
                track(0, 0.1, vec![Point::new(10.0, 20.0), Point::new(20.0, 20.0)]),
                track(0, 0.2, vec![Point::new(10.0, 30.0), Point::new(20.0, 30.0)]),
            ],
            Vec::new(),
        );

        let report = run_drc(&design, &DrcRules::default());
        let widths = with_rule(&report, "track-width");

        assert_eq!(widths.len(), 2);
        assert_eq!(widths.iter().filter(|v| v.severity == DrcSeverity::Error).count(), 1);
        assert_eq!(widths.iter().filter(|v| v.severity == DrcSeverity::Warning).count(), 1);
    }

    #[test]
    fn track_layer_rule_rejects_unknown_and_non_copper_layers() {
        let design = board(
            vec![
                track(9, 0.3, vec![Point::new(10.0, 10.0), Point::new(20.0, 10.0)]),
                track(2, 0.3, vec![Point::new(10.0, 20.0), Point::new(20.0, 20.0)]),
            ],
            Vec::new(),
        );

        let report = run_drc(&design, &DrcRules::default());
        let layers = with_rule(&report, "track-layer");

        assert_eq!(layers.len(), 2);
        assert!(layers.iter().all(|v| v.severity == DrcSeverity::Error));
    }

    #[test]
    fn clearance_rule_measures_same_layer_pairs_edge_to_edge() {
        let overlapping = board(
            vec![
                track(0, 0.25, vec![Point::new(10.0, 10.0), Point::new(30.0, 10.0)]),
                track(0, 0.25, vec![Point::new(10.0, 10.0), Point::new(30.0, 10.0)]),
            ],
            Vec::new(),
        );
        assert_eq!(count_rule(&run_drc(&overlapping, &DrcRules::default()), "clearance"), 1);

        let close = board(
            vec![
                track(0, 0.25, vec![Point::new(10.0, 10.0), Point::new(30.0, 10.0)]),
                track(0, 0.25, vec![Point::new(10.0, 10.4), Point::new(30.0, 10.4)]),
            ],
            Vec::new(),
        );
        assert_eq!(count_rule(&run_drc(&close, &DrcRules::default()), "clearance"), 1);

        let far = board(
            vec![
                track(0, 0.25, vec![Point::new(10.0, 10.0), Point::new(30.0, 10.0)]),
                track(0, 0.25, vec![Point::new(10.0, 10.5), Point::new(30.0, 10.5)]),
            ],
            Vec::new(),
        );
        assert_eq!(count_rule(&run_drc(&far, &DrcRules::default()), "clearance"), 0);

        let other_layer = board(
            vec![
                track(0, 0.25, vec![Point::new(10.0, 10.0), Point::new(30.0, 10.0)]),
                track(1, 0.25, vec![Point::new(10.0, 10.0), Point::new(30.0, 10.0)]),
            ],
            Vec::new(),
        );
        assert_eq!(count_rule(&run_drc(&other_layer, &DrcRules::default()), "clearance"), 0);
    }

    #[test]
    fn track_outside_board_names_the_track_once_and_skips_empty_outlines() {
        let design = board(
            vec![track(
                0,
                0.3,
                vec![Point::new(10.0, 10.0), Point::new(200.0, 10.0), Point::new(300.0, 20.0)],
            )],
            Vec::new(),
        );

        let report = run_drc(&design, &DrcRules::default());
        let outside = with_rule(&report, "track-outside-board");

        assert_eq!(outside.len(), 1);
        assert_eq!(outside[0].location, Some(Point::new(200.0, 10.0)));

        let empty_outline = PcbDesign { tracks: design.tracks.clone(), ..PcbDesign::default() };
        assert_eq!(
            count_rule(&run_drc(&empty_outline, &DrcRules::default()), "track-outside-board"),
            0
        );
    }

    #[test]
    fn via_outside_board_checks_the_centre() {
        let inside = board(Vec::new(), vec![via(0, 1, Point::new(50.0, 40.0))]);
        assert_eq!(count_rule(&run_drc(&inside, &DrcRules::default()), "via-outside-board"), 0);

        let outside = board(Vec::new(), vec![via(0, 1, Point::new(150.0, 40.0))]);
        let report = run_drc(&outside, &DrcRules::default());
        assert_eq!(count_rule(&report, "via-outside-board"), 1);
        assert_eq!(report.violations[0].location, Some(Point::new(150.0, 40.0)));
    }

    #[test]
    fn via_span_rule_covers_same_reversed_unknown_and_non_copper_layers() {
        let invalid = [
            via(0, 0, Point::new(50.0, 40.0)),
            via(0, 9, Point::new(50.0, 40.0)),
            via(0, 2, Point::new(50.0, 40.0)),
        ];

        for case in invalid {
            let design = board(Vec::new(), vec![case]);
            let report = run_drc(&design, &DrcRules::default());
            assert_eq!(count_rule(&report, "via-span"), 1);
            assert_eq!(count_rule(&report, "via-drill"), 0);
        }

        for case in [via(0, 1, Point::new(50.0, 40.0)), via(1, 0, Point::new(50.0, 40.0))] {
            let design = board(Vec::new(), vec![case]);
            assert_eq!(count_rule(&run_drc(&design, &DrcRules::default()), "via-span"), 0);
        }
    }

    #[test]
    fn via_span_rule_accepts_blind_and_buried_vias() {
        let mut design = PcbDesign {
            layers: vec![
                PcbLayer::new(0, "F.Cu", LayerKind::Copper),
                PcbLayer::new(1, "In1.Cu", LayerKind::Copper),
                PcbLayer::new(2, "In2.Cu", LayerKind::Copper),
                PcbLayer::new(3, "B.Cu", LayerKind::Copper),
            ],
            stackup: Stackup { layers: vec![0, 1, 2, 3] },
            ..board(Vec::new(), Vec::new())
        };
        design.vias = vec![
            via(0, 1, Point::new(50.0, 40.0)),
            via(2, 3, Point::new(40.0, 40.0)),
            via(1, 2, Point::new(60.0, 40.0)),
        ];

        let report = run_drc(&design, &DrcRules::default());
        assert_eq!(count_rule(&report, "via-span"), 0);
        assert!(report.is_valid());
    }

    #[test]
    fn rotated_pads_use_oriented_copper_for_containment_and_clearance() {
        let mut unrotated = pad(0.0, 0.0, None);
        unrotated.width = 4.0;
        unrotated.height = 0.4;
        let track = track(0, 0.25, vec![Point::new(46.0, 40.0), Point::new(48.0, 40.0)]);
        let design = PcbDesign {
            footprints: vec![footprint(Point::new(50.0, 40.0), vec![unrotated])],
            tracks: vec![track.clone()],
            ..board(Vec::new(), Vec::new())
        };
        assert_eq!(count_rule(&run_drc(&design, &DrcRules::default()), "clearance"), 1);

        let mut rotated = pad(0.0, 0.0, None);
        rotated.width = 4.0;
        rotated.height = 0.4;
        rotated.rotation = 90.0;
        let design = PcbDesign {
            footprints: vec![footprint(Point::new(50.0, 40.0), vec![rotated.clone()])],
            tracks: vec![track],
            ..board(Vec::new(), Vec::new())
        };
        assert_eq!(count_rule(&run_drc(&design, &DrcRules::default()), "clearance"), 0);

        let mut invalid_rotation = rotated;
        invalid_rotation.rotation = f64::NAN;
        let design = PcbDesign {
            footprints: vec![footprint(Point::new(50.0, 40.0), vec![invalid_rotation])],
            ..board(Vec::new(), Vec::new())
        };
        let report = run_drc(&design, &DrcRules::default());
        assert_eq!(count_rule(&report, "pad-rotation"), 1);
    }

    #[test]
    fn arcs_are_checked_as_track_like_copper() {
        let mut design = board(Vec::new(), Vec::new());
        design.arcs = vec![arc(
            0,
            0.25,
            Point::new(40.0, 40.0),
            Point::new(45.0, 45.0),
            Point::new(50.0, 40.0),
        )];
        assert_eq!(run_drc(&design, &DrcRules::default()).violations.len(), 0);

        design.tracks = vec![track(0, 0.25, vec![Point::new(40.0, 44.9), Point::new(50.0, 44.9)])];
        let report = run_drc(&design, &DrcRules::default());
        assert_eq!(count_rule(&report, "clearance"), 1);
        assert!(with_rule(&report, "clearance")[0].message.contains("arc"));

        design.tracks.clear();
        design.arcs[0].mid = Point::new(120.0, 90.0);
        let report = run_drc(&design, &DrcRules::default());
        assert_eq!(count_rule(&report, "track-outside-board"), 1);

        design.arcs[0].width = 0.0;
        let report = run_drc(&design, &DrcRules::default());
        assert_eq!(count_rule(&report, "track-width"), 1);
    }

    #[test]
    fn zone_fill_clearance_ignores_same_net_and_flags_foreign_copper() {
        let net = Uuid::new_v4();
        let polygon = vec![
            Point::new(20.0, 20.0),
            Point::new(30.0, 20.0),
            Point::new(30.0, 30.0),
            Point::new(20.0, 30.0),
        ];
        let mut design = PcbDesign {
            zones: vec![fill_zone(Some(net), polygon.clone())],
            ..board(Vec::new(), Vec::new())
        };
        design.tracks =
            vec![track(0, 0.25, vec![Point::new(15.0, 19.95), Point::new(35.0, 19.95)])];
        assert_eq!(count_rule(&run_drc(&design, &DrcRules::default()), "zone-clearance"), 1);

        design.tracks[0].net_id = net;
        assert_eq!(count_rule(&run_drc(&design, &DrcRules::default()), "zone-clearance"), 0);
    }

    #[test]
    fn keepouts_flag_tracks_vias_pads_footprints_and_fills_that_enter_them() {
        let polygon = vec![
            Point::new(10.0, 10.0),
            Point::new(20.0, 10.0),
            Point::new(20.0, 20.0),
            Point::new(10.0, 20.0),
        ];
        let keepout = ZoneKeepout {
            tracks: true,
            vias: true,
            pads: true,
            copper_pour: true,
            footprints: true,
        };
        let copper_fill = vec![
            Point::new(11.0, 11.0),
            Point::new(19.0, 11.0),
            Point::new(19.0, 19.0),
            Point::new(11.0, 19.0),
        ];
        let mut design = PcbDesign {
            zones: vec![
                BoardZone {
                    id: Uuid::new_v4(),
                    layers: vec![0, 1],
                    polygons: vec![polygon],
                    keepout: Some(keepout),
                    ..BoardZone::default()
                },
                fill_zone(None, copper_fill),
            ],
            tracks: vec![track(0, 0.25, vec![Point::new(5.0, 15.0), Point::new(25.0, 15.0)])],
            vias: vec![via(0, 1, Point::new(15.0, 15.0))],
            footprints: vec![footprint(Point::new(15.0, 15.0), vec![pad(0.0, 0.0, None)])],
            ..board(Vec::new(), Vec::new())
        };
        let report = run_drc(&design, &DrcRules::default());
        assert_eq!(count_rule(&report, "zone-keepout"), 5);

        design.zones[0].keepout = Some(ZoneKeepout::default());
        let report = run_drc(&design, &DrcRules::default());
        assert_eq!(count_rule(&report, "zone-keepout"), 0);
    }

    #[test]
    fn pad_shape_outline_is_used_for_clearance() {
        let mut circle = pad(0.0, 0.0, None);
        circle.width = 2.0;
        circle.height = 2.0;
        circle.shape = "circle".to_string();
        let track = track(0, 0.05, vec![Point::new(50.9, 40.9), Point::new(51.2, 40.9)]);
        let circle_design = PcbDesign {
            footprints: vec![footprint(Point::new(50.0, 40.0), vec![circle.clone()])],
            tracks: vec![track.clone()],
            ..board(Vec::new(), Vec::new())
        };
        assert_eq!(count_rule(&run_drc(&circle_design, &DrcRules::default()), "clearance"), 0);

        circle.shape = "rect".to_string();
        let rect_design = PcbDesign {
            footprints: vec![footprint(Point::new(50.0, 40.0), vec![circle])],
            tracks: vec![track],
            ..board(Vec::new(), Vec::new())
        };
        assert_eq!(count_rule(&run_drc(&rect_design, &DrcRules::default()), "clearance"), 1);
    }

    #[test]
    fn via_drill_rule_covers_zero_large_drill_and_thin_ring() {
        let zero = board(Vec::new(), vec![via(0, 1, Point::new(50.0, 40.0))]);
        let mut zero_drill = zero.clone();
        zero_drill.vias[0].drill = 0.0;
        let report = run_drc(&zero_drill, &DrcRules::default());
        assert_eq!(with_rule(&report, "via-drill")[0].severity, DrcSeverity::Error);

        let mut too_large = zero.clone();
        too_large.vias[0].drill = 0.7;
        let report = run_drc(&too_large, &DrcRules::default());
        assert_eq!(with_rule(&report, "via-drill")[0].severity, DrcSeverity::Error);

        let mut thin_ring = zero;
        thin_ring.vias[0].drill = 0.55;
        let report = run_drc(&thin_ring, &DrcRules::default());
        assert_eq!(with_rule(&report, "via-drill")[0].severity, DrcSeverity::Warning);
        assert!(report.is_valid());

        let acceptable = board(Vec::new(), vec![via(0, 1, Point::new(50.0, 40.0))]);
        assert_eq!(count_rule(&run_drc(&acceptable, &DrcRules::default()), "via-drill"), 0);
    }

    #[test]
    fn track_path_rule_rejects_short_and_non_finite_paths() {
        let short = board(vec![track(0, 0.3, vec![Point::new(10.0, 10.0)])], Vec::new());
        assert_eq!(count_rule(&run_drc(&short, &DrcRules::default()), "track-path"), 1);

        let non_finite = board(
            vec![track(0, 0.3, vec![Point::new(10.0, 10.0), Point::new(f64::NAN, 10.0)])],
            Vec::new(),
        );
        assert_eq!(count_rule(&run_drc(&non_finite, &DrcRules::default()), "track-path"), 1);
    }

    #[test]
    fn empty_design_is_valid_and_counts_filter_by_severity() {
        let report = run_drc(&PcbDesign::default(), &DrcRules::default());
        assert!(report.violations.is_empty());
        assert!(report.is_valid());
        assert_eq!(report.count(DrcSeverity::Error), 0);
        assert_eq!(report.count(DrcSeverity::Warning), 0);

        let thin = board(
            vec![track(0, 0.1, vec![Point::new(10.0, 10.0), Point::new(20.0, 10.0)])],
            Vec::new(),
        );
        let report = run_drc(&thin, &DrcRules::default());
        assert!(report.is_valid());
        assert_eq!(report.count(DrcSeverity::Warning), 1);
        assert_eq!(report.count(DrcSeverity::Error), 0);
    }

    #[test]
    fn report_order_is_deterministic_and_independent_of_track_order() {
        let first = track(0, 0.1, vec![Point::new(10.0, 10.0), Point::new(30.0, 10.0)]);
        let second = track(0, 0.1, vec![Point::new(10.0, 10.0), Point::new(30.0, 10.0)]);

        let forwards = board(vec![first.clone(), second.clone()], Vec::new());
        let backwards = board(vec![second, first], Vec::new());

        let first_report = run_drc(&forwards, &DrcRules::default());
        let second_report = run_drc(&backwards, &DrcRules::default());
        let repeated = run_drc(&forwards, &DrcRules::default());

        assert_eq!(first_report, second_report);
        assert_eq!(first_report, repeated);

        let clearance = with_rule(&first_report, "clearance");
        assert_eq!(clearance.len(), 1);
        assert_eq!(clearance[0].objects.len(), 2);
        let mut sorted = clearance[0].objects.clone();
        sorted.sort_by_key(|id| id.to_string());
        assert_eq!(clearance[0].objects, sorted);
    }

    #[test]
    fn drc_rules_validate_requires_finite_positive_limits() {
        assert!(DrcRules::default().validate().is_ok());

        let cases = [
            (DrcRules { min_track_width: 0.0, ..DrcRules::default() }, "min_track_width"),
            (DrcRules { clearance: f64::NAN, ..DrcRules::default() }, "clearance"),
            (DrcRules { min_annular_ring: -0.1, ..DrcRules::default() }, "min_annular_ring"),
            (DrcRules { min_via_drill: f64::INFINITY, ..DrcRules::default() }, "min_via_drill"),
        ];

        for (rules, field) in cases {
            let error = rules.validate().expect_err("invalid limits must be rejected");
            assert_eq!(error.field, field);
            assert!(error.to_string().contains(field));
        }
    }

    #[test]
    fn run_drc_reports_invalid_rules_and_falls_back_to_defaults() {
        let design = board(
            vec![
                track(0, 0.25, vec![Point::new(10.0, 10.0), Point::new(30.0, 10.0)]),
                track(0, 0.25, vec![Point::new(10.0, 10.4), Point::new(30.0, 10.4)]),
            ],
            Vec::new(),
        );

        let report = run_drc(&design, &DrcRules { clearance: f64::NAN, ..DrcRules::default() });

        assert!(!report.is_valid());
        assert_eq!(count_rule(&report, "drc-rules"), 1);
        assert_eq!(count_rule(&report, "clearance"), 1);
    }

    #[test]
    fn track_width_rule_flags_non_finite_widths() {
        let design = board(
            vec![
                track(0, f64::NAN, vec![Point::new(10.0, 10.0), Point::new(20.0, 10.0)]),
                track(0, f64::INFINITY, vec![Point::new(10.0, 20.0), Point::new(20.0, 20.0)]),
            ],
            Vec::new(),
        );

        let report = run_drc(&design, &DrcRules::default());
        let widths = with_rule(&report, "track-width");

        assert_eq!(widths.len(), 2);
        assert!(widths.iter().all(|violation| violation.severity == DrcSeverity::Error));
        assert!(!report.is_valid());
    }

    #[test]
    fn via_drill_rule_rejects_non_finite_and_non_positive_dimensions() {
        let base = board(Vec::new(), vec![via(0, 1, Point::new(50.0, 40.0))]);

        for (drill, diameter) in [(f64::NAN, 0.6), (0.3, f64::INFINITY), (-0.1, 0.6), (0.3, 0.0)] {
            let mut design = base.clone();
            design.vias[0].drill = drill;
            design.vias[0].diameter = diameter;

            let report = run_drc(&design, &DrcRules::default());
            let violations = with_rule(&report, "via-drill");

            assert_eq!(violations.len(), 1, "drill {drill}, diameter {diameter}");
            assert_eq!(violations[0].severity, DrcSeverity::Error);
        }
    }

    #[test]
    fn via_drill_rule_enforces_the_minimum_drill_limit() {
        let design = board(Vec::new(), vec![via(0, 1, Point::new(50.0, 40.0))]);
        let rules = DrcRules { min_via_drill: 0.4, ..DrcRules::default() };

        let report = run_drc(&design, &rules);
        let violations = with_rule(&report, "via-drill");

        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].severity, DrcSeverity::Error);
        assert!(violations[0].message.contains("minimum"));
    }

    #[test]
    fn via_ring_uses_the_annular_ring_limit_not_the_track_width_limit() {
        let design = board(Vec::new(), vec![via(0, 1, Point::new(50.0, 40.0))]);

        let decoupled =
            DrcRules { min_track_width: 4.0, min_annular_ring: 0.05, ..DrcRules::default() };
        assert_eq!(count_rule(&run_drc(&design, &decoupled), "via-drill"), 0);

        let strict_ring = DrcRules { min_annular_ring: 0.2, ..DrcRules::default() };
        let report = run_drc(&design, &strict_ring);
        let violations = with_rule(&report, "via-drill");

        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].severity, DrcSeverity::Warning);
    }

    #[test]
    fn clearance_rule_ignores_tracks_on_the_same_net() {
        let net = Uuid::new_v4();
        let path = vec![Point::new(10.0, 10.0), Point::new(30.0, 10.0)];
        let mut first = track(0, 0.25, path.clone());
        let mut second = track(0, 0.25, path);
        first.net_id = net;
        second.net_id = net;

        let same_net = board(vec![first, second], Vec::new());
        assert_eq!(count_rule(&run_drc(&same_net, &DrcRules::default()), "clearance"), 0);

        let different_nets = board(
            vec![
                track(0, 0.25, vec![Point::new(10.0, 10.0), Point::new(30.0, 10.0)]),
                track(0, 0.25, vec![Point::new(10.0, 10.0), Point::new(30.0, 10.0)]),
            ],
            Vec::new(),
        );
        assert_eq!(count_rule(&run_drc(&different_nets, &DrcRules::default()), "clearance"), 1);
    }

    #[test]
    fn drc_rules_load_defaults_for_missing_fields() {
        let rules: DrcRules = serde_json::from_str(r#"{"min_track_width":0.2,"clearance":0.25}"#)
            .expect("partial rules should load");

        assert_eq!(rules.min_track_width, 0.2);
        assert_eq!(rules.clearance, 0.25);
        assert_eq!(rules.min_annular_ring, DrcRules::default().min_annular_ring);
        assert_eq!(rules.min_via_drill, DrcRules::default().min_via_drill);
    }

    #[test]
    fn clearance_rule_covers_via_to_track_pairs() {
        let track = track(0, 0.25, vec![Point::new(10.0, 10.0), Point::new(30.0, 10.0)]);

        let close = board(vec![track.clone()], vec![via(0, 1, Point::new(20.0, 10.3))]);
        assert_eq!(count_rule(&run_drc(&close, &DrcRules::default()), "clearance"), 1);

        let far = board(vec![track.clone()], vec![via(0, 1, Point::new(20.0, 15.0))]);
        assert_eq!(count_rule(&run_drc(&far, &DrcRules::default()), "clearance"), 0);

        let other_layer = board(vec![track], vec![via(1, 1, Point::new(20.0, 10.3))]);
        assert_eq!(count_rule(&run_drc(&other_layer, &DrcRules::default()), "clearance"), 0);
    }

    #[test]
    fn pads_are_checked_for_size_and_board_containment() {
        let inside = PcbDesign {
            footprints: vec![footprint(Point::new(20.0, 20.0), vec![pad(0.0, 0.0, None)])],
            ..board(Vec::new(), Vec::new())
        };
        let report = run_drc(&inside, &DrcRules::default());
        assert_eq!(count_rule(&report, "pad-size"), 0);
        assert_eq!(count_rule(&report, "pad-outside-board"), 0);

        let outside = PcbDesign {
            footprints: vec![footprint(Point::new(150.0, 20.0), vec![pad(0.0, 0.0, None)])],
            ..board(Vec::new(), Vec::new())
        };
        let report = run_drc(&outside, &DrcRules::default());
        assert_eq!(count_rule(&report, "pad-outside-board"), 1);

        let mut invalid = inside;
        invalid.footprints[0].pad_positions[0].width = 0.0;
        let report = run_drc(&invalid, &DrcRules::default());
        assert_eq!(count_rule(&report, "pad-size"), 1);
        assert_eq!(count_rule(&report, "pad-outside-board"), 0);
    }

    #[test]
    fn clearance_rule_covers_pad_to_track_and_pad_to_via() {
        let net = Uuid::new_v4();
        let placed = |pad: PadPosition| PcbDesign {
            footprints: vec![footprint(Point::new(20.0, 10.0), vec![pad])],
            ..board(Vec::new(), Vec::new())
        };

        let close_track = PcbDesign {
            tracks: vec![track(0, 0.25, vec![Point::new(10.0, 10.7), Point::new(30.0, 10.7)])],
            ..placed(pad(0.0, 0.0, None))
        };
        assert_eq!(count_rule(&run_drc(&close_track, &DrcRules::default()), "clearance"), 1);

        let same_net = PcbDesign {
            tracks: vec![Track {
                net_id: net,
                ..track(0, 0.25, vec![Point::new(10.0, 10.7), Point::new(30.0, 10.7)])
            }],
            ..placed(pad(0.0, 0.0, Some(net)))
        };
        assert_eq!(count_rule(&run_drc(&same_net, &DrcRules::default()), "clearance"), 0);

        let other_layer = PcbDesign {
            tracks: vec![track(1, 0.25, vec![Point::new(10.0, 10.7), Point::new(30.0, 10.7)])],
            ..placed(pad(0.0, 0.0, None))
        };
        assert_eq!(count_rule(&run_drc(&other_layer, &DrcRules::default()), "clearance"), 0);

        let close_via = PcbDesign {
            vias: vec![via(0, 1, Point::new(20.0, 10.9))],
            ..placed(pad(0.0, 0.0, None))
        };
        assert_eq!(count_rule(&run_drc(&close_via, &DrcRules::default()), "clearance"), 1);
    }

    #[test]
    fn clearance_rule_covers_pads_between_footprints_and_exempts_one_footprint() {
        let apart = PcbDesign {
            footprints: vec![
                footprint(Point::new(20.0, 10.0), vec![pad(0.0, 0.0, None)]),
                footprint(Point::new(21.0, 10.0), vec![pad(0.0, 0.0, None)]),
            ],
            ..board(Vec::new(), Vec::new())
        };
        assert_eq!(count_rule(&run_drc(&apart, &DrcRules::default()), "clearance"), 1);

        let same_footprint = PcbDesign {
            footprints: vec![footprint(
                Point::new(20.0, 10.0),
                vec![pad(0.0, 0.0, None), pad(0.5, 0.0, None)],
            )],
            ..board(Vec::new(), Vec::new())
        };
        assert_eq!(count_rule(&run_drc(&same_footprint, &DrcRules::default()), "clearance"), 0);

        let net = Uuid::new_v4();
        let same_net = PcbDesign {
            footprints: vec![
                footprint(Point::new(20.0, 10.0), vec![pad(0.0, 0.0, Some(net))]),
                footprint(Point::new(21.0, 10.0), vec![pad(0.0, 0.0, Some(net))]),
            ],
            ..board(Vec::new(), Vec::new())
        };
        assert_eq!(count_rule(&run_drc(&same_net, &DrcRules::default()), "clearance"), 0);
    }

    #[test]
    fn net_classes_and_custom_rules_raise_drc_limits() {
        use crate::constraints::{CustomRule, NetClass};

        let mut design = board(Vec::new(), Vec::new());
        let power = design.create_net("POWER").expect("net");
        let signal = design.create_net("SIG").expect("net");
        design.tracks.push(Track {
            id: Uuid::from_u128(501),
            net_id: power,
            layer: 0,
            width: 0.2,
            path: vec![Point::new(10.0, 10.0), Point::new(20.0, 10.0)],
        });
        design.tracks.push(Track {
            id: Uuid::from_u128(502),
            net_id: signal,
            layer: 0,
            width: 0.25,
            path: vec![Point::new(10.0, 10.5), Point::new(20.0, 10.5)],
        });
        design.vias.push(Via {
            id: Uuid::from_u128(503),
            net_id: Some(power),
            position: Point::new(5.0, 5.0),
            layer_start: 0,
            layer_end: 1,
            diameter: 0.8,
            drill: 0.3,
        });

        let rules = DrcRules { clearance: 0.2, ..DrcRules::default() };
        let clean = run_drc(&design, &rules);
        assert!(clean.violations.is_empty(), "{:?}", clean.violations);

        design
            .set_constraints(
                vec![NetClass {
                    name: "Power".into(),
                    members: vec!["POWER".into()],
                    clearance: Some(0.4),
                    track_width: Some(0.3),
                    via_drill: Some(0.4),
                    ..NetClass::default()
                }],
                Vec::new(),
                Vec::new(),
            )
            .expect("class");
        let report = run_drc(&design, &rules);
        assert_eq!(count_rule(&report, "clearance"), 1);
        assert_eq!(count_rule(&report, "track-width"), 1);
        assert_eq!(count_rule(&report, "via-drill"), 1);

        design
            .set_custom_rules(vec![CustomRule {
                name: "Tight overrides".into(),
                net_class: "Power".into(),
                layer: Some(0),
                min_clearance: Some(0.6),
                min_annular_ring: Some(0.3),
                ..CustomRule::default()
            }])
            .expect("rules");
        design.vias[0].drill = 0.45;
        design.vias[0].diameter = 0.9;
        let report = run_drc(&design, &rules);
        assert_eq!(count_rule(&report, "clearance"), 1);
        assert!(
            report.violations.iter().any(|violation| violation.rule_id == "clearance"
                && violation.message.contains("0.6 mm"))
        );
        assert_eq!(count_rule(&report, "via-drill"), 1);
        assert!(report.violations.iter().any(|violation| violation.rule_id == "via-drill"
            && violation.severity == DrcSeverity::Warning
            && violation.message.contains("annular ring")));
    }

    #[test]
    fn differential_pairs_report_gap_and_length_findings() {
        use crate::constraints::DifferentialPair;

        let mut design = board(Vec::new(), Vec::new());
        let positive = design.create_net("USB_D+").expect("net");
        let negative = design.create_net("USB_D-").expect("net");
        design.tracks.push(Track {
            id: Uuid::from_u128(601),
            net_id: positive,
            layer: 0,
            width: 0.2,
            path: vec![Point::new(10.0, 10.0), Point::new(20.0, 10.0)],
        });
        design.tracks.push(Track {
            id: Uuid::from_u128(602),
            net_id: negative,
            layer: 0,
            width: 0.2,
            path: vec![Point::new(10.0, 10.25), Point::new(20.0, 10.25)],
        });
        design
            .set_differential_pairs(vec![DifferentialPair {
                name: "USB".into(),
                positive_net: positive,
                negative_net: negative,
                width: 0.2,
                gap: 0.3,
                max_length_delta: Some(1.0),
            }])
            .expect("pair");
        let report = run_drc(&design, &DrcRules::default());
        assert_eq!(count_rule(&report, "diff-pair-gap"), 1);
        assert_eq!(count_rule(&report, "diff-pair-length"), 0);

        design.tracks[1].path = vec![Point::new(10.0, 12.0), Point::new(15.0, 12.0)];
        design.differential_pairs[0].gap = 0.2;
        let report = run_drc(&design, &DrcRules::default());
        assert_eq!(count_rule(&report, "diff-pair-gap"), 0);
        assert_eq!(count_rule(&report, "diff-pair-length"), 1);
        assert!(report.count(DrcSeverity::Warning) >= 1);

        design.differential_pairs[0].gap = 0.0;
        let invalid = run_drc(&design, &DrcRules::default());
        assert_eq!(count_rule(&invalid, "rule-setup"), 1);
        assert_eq!(count_rule(&invalid, "diff-pair-gap"), 0);
    }

    #[test]
    fn invalid_stored_constraints_report_rule_setup_errors() {
        use crate::constraints::NetClass;

        let mut design = board(Vec::new(), Vec::new());
        design.net_classes.push(NetClass { name: " ".into(), ..NetClass::default() });
        design.net_classes.push(NetClass {
            name: "Dup".into(),
            clearance: Some(0.3),
            ..NetClass::default()
        });
        design.net_classes.push(NetClass {
            name: "Dup".into(),
            clearance: Some(0.4),
            ..NetClass::default()
        });
        let report = run_drc(&design, &DrcRules::default());
        assert_eq!(count_rule(&report, "rule-setup"), 2);
        assert!(!report.is_valid());
    }
}
