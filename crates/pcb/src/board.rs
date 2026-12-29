//! Typed board constructs that KiCad stores outside pads, tracks and vias.
//!
//! Zones, copper arcs and board graphics used to be retained only as opaque
//! source nodes. These types make their geometry and connectivity available to
//! KaiCad's engines while keeping unmodelled children on
//! [`core::PreservedNode`] so a round trip still preserves them.

use std::collections::HashMap;

use core::{Point, PreservedNode};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// One filled area produced by a copper zone.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ZoneFill {
    /// Copper layer containing the fill, when KiCad records one per fill.
    #[serde(default)]
    pub layer: Option<u16>,
    /// Filled polygon in board coordinates.
    #[serde(default)]
    pub points: Vec<Point>,
    /// Whether KiCad marked this polygon as an isolated island.
    #[serde(default)]
    pub island: bool,
}

/// The object types a keepout zone forbids.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZoneKeepout {
    /// Tracks and copper arcs may not enter the zone.
    #[serde(default)]
    pub tracks: bool,
    /// Vias may not enter the zone.
    #[serde(default)]
    pub vias: bool,
    /// Pads may not enter the zone.
    #[serde(default)]
    pub pads: bool,
    /// Copper pours may not enter the zone.
    #[serde(default)]
    pub copper_pour: bool,
    /// Footprints may not enter the zone.
    #[serde(default)]
    pub footprints: bool,
}

impl ZoneKeepout {
    /// Whether every object flag is clear.
    pub fn is_empty(&self) -> bool {
        !self.tracks && !self.vias && !self.pads && !self.copper_pour && !self.footprints
    }
}

/// How a copper zone treats isolated copper islands during a pour.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum IslandRemoval {
    /// Remove every island not connected to same-net copper.
    Always,
    /// Keep every island.
    #[default]
    Never,
    /// Remove unconnected islands smaller than the area limit.
    BelowArea {
        /// Minimum island area in square millimetres.
        area_min: f64,
    },
}

/// A copper zone, rule area or keepout.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BoardZone {
    /// Stable source UUID, or a deterministic id when the file has none.
    #[serde(default)]
    pub id: Uuid,
    /// Net connected to the zone, when it has one.
    #[serde(default)]
    pub net_id: Option<Uuid>,
    /// Layers the zone applies to.
    #[serde(default)]
    pub layers: Vec<u16>,
    /// Zone outline polygons in board coordinates.
    #[serde(default)]
    pub polygons: Vec<Vec<Point>>,
    /// Filled copper polygons from the last zone fill.
    #[serde(default)]
    pub fills: Vec<ZoneFill>,
    /// Keepout rules, when this is a rule area rather than a copper zone.
    #[serde(default)]
    pub keepout: Option<ZoneKeepout>,
    /// User-visible zone name.
    #[serde(default)]
    pub name: String,
    /// Zone priority; higher-priority zones win where fills overlap.
    #[serde(default)]
    pub priority: i32,
    /// Thermal-relief gap in millimetres, or `None` for solid connections.
    #[serde(default)]
    pub thermal_gap: Option<f64>,
    /// Thermal-relief spoke width in millimetres; the pour uses 0.5 when unset.
    #[serde(default)]
    pub thermal_bridge_width: Option<f64>,
    /// How the pour removes isolated copper islands.
    #[serde(default)]
    pub island_removal: IslandRemoval,
    /// Unmodelled zone children retained for export.
    #[serde(default)]
    pub preserved: Vec<PreservedNode>,
    /// Unmodelled children inside the `fill` node, retained for export.
    #[serde(default)]
    pub fill_preserved: Vec<PreservedNode>,
}

impl BoardZone {
    /// Whether this zone is a rule area.
    pub fn is_keepout(&self) -> bool {
        self.keepout.is_some()
    }

    /// Filled copper on `layer`, including fills without an explicit layer.
    pub fn filled_polygons(&self, layer: u16) -> impl Iterator<Item = &[Point]> {
        self.fills.iter().filter_map(move |fill| {
            let belongs = match fill.layer {
                Some(fill_layer) => fill_layer == layer,
                None => self.layers.contains(&layer),
            };
            (belongs && fill.points.len() >= 3).then_some(fill.points.as_slice())
        })
    }
}

/// A copper arc on a single copper layer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BoardArc {
    /// Stable source UUID, or a deterministic id when the file has none.
    pub id: Uuid,
    /// Net connected by the arc.
    #[serde(default)]
    pub net_id: Uuid,
    /// Copper layer id.
    pub layer: u16,
    /// Copper width in millimetres.
    #[serde(default = "crate::default_track_width")]
    pub width: f64,
    /// Arc start point.
    pub start: Point,
    /// Point on the arc between its endpoints.
    pub mid: Point,
    /// Arc end point.
    pub end: Point,
    /// Unmodelled arc children retained for export.
    #[serde(default)]
    pub preserved: Vec<PreservedNode>,
}

/// Geometry of a graphical board object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum BoardGraphicKind {
    /// A straight line from `start` to `end`.
    Line { start: Point, end: Point },
    /// An axis-aligned rectangle.
    Rectangle { start: Point, end: Point },
    /// A circle from its center to a point on its radius.
    Circle { center: Point, end: Point },
    /// A circular arc through three points.
    Arc { start: Point, mid: Point, end: Point },
    /// A closed polygon.
    Polygon { points: Vec<Point> },
    /// Text at a board position.
    Text { text: String, position: Point, rotation: f64 },
}

impl Default for BoardGraphicKind {
    fn default() -> Self {
        Self::Line { start: Point::default(), end: Point::default() }
    }
}

/// A standalone graphical object on a board layer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardGraphic {
    /// Stable source UUID, or a deterministic id when the file has none.
    #[serde(default)]
    pub id: Uuid,
    /// Shape and coordinates.
    #[serde(default)]
    pub kind: BoardGraphicKind,
    /// Layer id the object is drawn on.
    pub layer: u16,
    /// Stroke width in millimetres, or zero for unfilled text.
    #[serde(default)]
    pub width: f64,
    /// Fill mode from the source, for example `none` or `solid`.
    #[serde(default)]
    pub fill: String,
    /// Font height in millimetres for [`BoardGraphicKind::Text`].
    #[serde(default = "default_board_text_size")]
    pub text_size: f64,
    /// Pre-rendered glyph outline polygons for text with an outline font.
    #[serde(default)]
    pub text_polygons: Vec<Vec<Point>>,
    /// Unmodelled graphic children retained for export.
    #[serde(default)]
    pub preserved: Vec<PreservedNode>,
}

fn default_board_text_size() -> f64 {
    1.27
}

impl Default for BoardGraphic {
    fn default() -> Self {
        Self {
            id: Uuid::nil(),
            kind: BoardGraphicKind::default(),
            layer: 0,
            width: 0.0,
            fill: String::new(),
            text_size: default_board_text_size(),
            text_polygons: Vec::new(),
            preserved: Vec::new(),
        }
    }
}

impl BoardGraphic {
    /// Whether the source marks this graphic as filled.
    pub fn is_filled(&self) -> bool {
        !matches!(self.fill.as_str(), "" | "none" | "no")
    }
}

/// Sample a circular arc through three points.
///
/// The result starts at `start`, ends at `end`, and contains `segments + 1`
/// points when the points are not collinear. Collinear or non-finite input
/// falls back to the straight segment between the endpoints. The arc always
/// follows the side containing `mid`.
pub fn sample_arc(start: Point, mid: Point, end: Point, segments: usize) -> Vec<Point> {
    if !finite(start) || !finite(mid) || !finite(end) {
        return vec![start, end];
    }
    let determinant =
        2.0 * (start.x * (mid.y - end.y) + mid.x * (end.y - start.y) + end.x * (start.y - mid.y));
    if determinant.abs() <= 1e-12 {
        if start == end {
            return vec![start];
        }
        return vec![start, end];
    }

    let start_sq = start.x * start.x + start.y * start.y;
    let mid_sq = mid.x * mid.x + mid.y * mid.y;
    let end_sq = end.x * end.x + end.y * end.y;
    let center = Point::new(
        (start_sq * (mid.y - end.y) + mid_sq * (end.y - start.y) + end_sq * (start.y - mid.y))
            / determinant,
        (start_sq * (end.x - mid.x) + mid_sq * (start.x - end.x) + end_sq * (mid.x - start.x))
            / determinant,
    );
    let radius = center.distance_to(&start);
    let start_angle = (start.y - center.y).atan2(start.x - center.x);
    let mid_angle = (mid.y - center.y).atan2(mid.x - center.x);
    let end_angle = (end.y - center.y).atan2(end.x - center.x);

    let ccw_total = positive_angle(end_angle - start_angle);
    let ccw_mid = positive_angle(mid_angle - start_angle);
    let sweep = if ccw_mid <= ccw_total + 1e-12 {
        ccw_total
    } else {
        ccw_total - 2.0 * std::f64::consts::PI
    };

    let segments = segments.max(2);
    let mut points = Vec::with_capacity(segments + 1);
    for index in 0..=segments {
        let fraction = index as f64 / segments as f64;
        let angle = start_angle + sweep * fraction;
        points.push(Point::new(center.x + radius * angle.cos(), center.y + radius * angle.sin()));
    }
    points[0] = start;
    if let Some(last) = points.last_mut() {
        *last = end;
    }
    points
}

fn positive_angle(angle: f64) -> f64 {
    let full = 2.0 * std::f64::consts::PI;
    ((angle % full) + full) % full
}

fn finite(point: Point) -> bool {
    point.x.is_finite() && point.y.is_finite()
}

/// Whether `point` lies inside or on a polygon.
pub(crate) fn polygon_contains(polygon: &[Point], point: &Point) -> bool {
    if polygon.len() < 3 || !point.x.is_finite() || !point.y.is_finite() {
        return false;
    }
    let mut inside = false;
    for (index, start) in polygon.iter().enumerate() {
        let end = &polygon[(index + 1) % polygon.len()];
        if point.distance_to_segment(start, end) <= 1e-9 {
            return true;
        }
        if (start.y > point.y) != (end.y > point.y) {
            let crossing_x = start.x + (point.y - start.y) * (end.x - start.x) / (end.y - start.y);
            if point.x < crossing_x {
                inside = !inside;
            }
        }
    }
    inside
}

/// Spatial grid of polygon boundary edges, used as a DRC and pour broad phase.
///
/// Edges are bucketed into 1 mm cells. Queries only inspect edges near the
/// query shape, like KiCad's edge R-tree, so high-resolution outline arcs do
/// not slow down every clearance check.
pub(crate) struct EdgeGrid {
    edges: Vec<(Point, Point)>,
    cell: f64,
    cells: HashMap<(i32, i32), Vec<usize>>,
}

impl EdgeGrid {
    pub(crate) fn new(polygon: &[Point]) -> Option<Self> {
        if polygon.len() < 3
            || polygon.iter().any(|point| !point.x.is_finite() || !point.y.is_finite())
        {
            return None;
        }
        let cell = 1.0;
        let edges: Vec<(Point, Point)> = polygon
            .iter()
            .enumerate()
            .map(|(index, start)| (*start, polygon[(index + 1) % polygon.len()]))
            .collect();
        let mut cells: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (index, (start, end)) in edges.iter().enumerate() {
            let min_x = (start.x.min(end.x) / cell).floor() as i32;
            let max_x = (start.x.max(end.x) / cell).floor() as i32;
            let min_y = (start.y.min(end.y) / cell).floor() as i32;
            let max_y = (start.y.max(end.y) / cell).floor() as i32;
            for x in min_x..=max_x {
                for y in min_y..=max_y {
                    cells.entry((x, y)).or_default().push(index);
                }
            }
        }
        Some(Self { edges, cell, cells })
    }

    pub(crate) fn edges(&self) -> &[(Point, Point)] {
        &self.edges
    }

    fn for_edges_in(
        &self,
        min_x: f64,
        min_y: f64,
        max_x: f64,
        max_y: f64,
        mut visit: impl FnMut((Point, Point)),
    ) {
        if [min_x, min_y, max_x, max_y].iter().any(|value| !value.is_finite()) {
            return;
        }
        let min_x = (min_x / self.cell).floor() as i32;
        let max_x = (max_x / self.cell).floor() as i32;
        let min_y = (min_y / self.cell).floor() as i32;
        let max_y = (max_y / self.cell).floor() as i32;
        for x in min_x..=max_x {
            for y in min_y..=max_y {
                if let Some(indices) = self.cells.get(&(x, y)) {
                    for &index in indices {
                        visit(self.edges[index]);
                    }
                }
            }
        }
    }

    pub(crate) fn min_distance_to_point(&self, point: &Point, reach: f64) -> f64 {
        if !point.x.is_finite() || !point.y.is_finite() || !reach.is_finite() || reach < 0.0 {
            return f64::INFINITY;
        }
        let reach = reach + 1e-9;
        let mut distance = f64::INFINITY;
        self.for_edges_in(
            point.x - reach,
            point.y - reach,
            point.x + reach,
            point.y + reach,
            |(start, end)| {
                distance = distance.min(point.distance_to_segment(&start, &end));
            },
        );
        distance
    }

    pub(crate) fn min_distance_to_segment(&self, start: &Point, end: &Point, reach: f64) -> f64 {
        if !start.x.is_finite()
            || !start.y.is_finite()
            || !end.x.is_finite()
            || !end.y.is_finite()
            || !reach.is_finite()
            || reach < 0.0
        {
            return f64::INFINITY;
        }
        let reach = reach + 1e-9;
        let mut distance = f64::INFINITY;
        self.for_edges_in(
            start.x.min(end.x) - reach,
            start.y.min(end.y) - reach,
            start.x.max(end.x) + reach,
            start.y.max(end.y) + reach,
            |(edge_start, edge_end)| {
                distance = distance.min(core::geometry::segment_distance(
                    start,
                    end,
                    &edge_start,
                    &edge_end,
                ));
            },
        );
        distance
    }

    pub(crate) fn min_distance_to_rect(
        &self,
        min_x: f64,
        min_y: f64,
        max_x: f64,
        max_y: f64,
        reach: f64,
    ) -> f64 {
        if [min_x, min_y, max_x, max_y, reach].iter().any(|value| !value.is_finite()) || reach < 0.0
        {
            return f64::INFINITY;
        }
        let reach = reach + 1e-9;
        let corners = [
            Point::new(min_x, min_y),
            Point::new(max_x, min_y),
            Point::new(max_x, max_y),
            Point::new(min_x, max_y),
        ];
        let mut distance = f64::INFINITY;
        self.for_edges_in(min_x - reach, min_y - reach, max_x + reach, max_y + reach, |edge| {
            for index in 0..4 {
                distance = distance.min(core::geometry::segment_distance(
                    &corners[index],
                    &corners[(index + 1) % 4],
                    &edge.0,
                    &edge.1,
                ));
            }
        });
        distance
    }
}

/// Distance from a point to a polygon boundary, or zero when inside.
pub(crate) fn polygon_distance_to_point(polygon: &[Point], point: &Point) -> f64 {
    if polygon.len() < 2 {
        return f64::INFINITY;
    }
    if polygon_contains(polygon, point) {
        return 0.0;
    }
    polygon
        .iter()
        .enumerate()
        .map(|(index, start)| {
            let end = &polygon[(index + 1) % polygon.len()];
            point.distance_to_segment(start, end)
        })
        .fold(f64::INFINITY, f64::min)
}

/// Distance between two polygons, or zero when they overlap or contain one
/// another.
pub(crate) fn polygon_distance(first: &[Point], second: &[Point]) -> f64 {
    if first.len() < 2 || second.len() < 2 {
        return f64::INFINITY;
    }
    if first.iter().any(|point| polygon_contains(second, point))
        || second.iter().any(|point| polygon_contains(first, point))
    {
        return 0.0;
    }
    let mut distance = f64::INFINITY;
    for (first_index, first_start) in first.iter().enumerate() {
        let first_end = &first[(first_index + 1) % first.len()];
        for (second_index, second_start) in second.iter().enumerate() {
            let second_end = &second[(second_index + 1) % second.len()];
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

/// Distance between a path and a polygon, or zero when they touch or overlap.
pub(crate) fn polygon_distance_to_path(polygon: &[Point], path: &[Point]) -> f64 {
    if polygon.len() < 2 || path.is_empty() {
        return f64::INFINITY;
    }
    if path.iter().any(|point| polygon_contains(polygon, point)) {
        return 0.0;
    }
    if path.len() == 1 {
        return polygon_distance_to_point(polygon, &path[0]);
    }
    let mut distance = f64::INFINITY;
    for window in path.windows(2) {
        let start = &window[0];
        let end = &window[1];
        for (polygon_index, polygon_start) in polygon.iter().enumerate() {
            let polygon_end = &polygon[(polygon_index + 1) % polygon.len()];
            distance = distance.min(core::geometry::segment_distance(
                start,
                end,
                polygon_start,
                polygon_end,
            ));
        }
    }
    distance
}

#[cfg(test)]
mod tests {
    use super::{
        BoardZone, ZoneFill, ZoneKeepout, polygon_contains, polygon_distance,
        polygon_distance_to_path, sample_arc,
    };
    use core::Point;
    use uuid::Uuid;

    #[test]
    fn arc_sampling_starts_and_ends_at_the_requested_points() {
        let points =
            sample_arc(Point::new(0.0, 0.0), Point::new(1.0, 1.0), Point::new(2.0, 0.0), 8);

        assert_eq!(points.len(), 9);
        assert_eq!(points.first(), Some(&Point::new(0.0, 0.0)));
        assert_eq!(points.last(), Some(&Point::new(2.0, 0.0)));
        assert!(points.iter().any(|point| point.y > 0.9));
    }

    #[test]
    fn collinear_arcs_keep_both_endpoints() {
        let points =
            sample_arc(Point::new(0.0, 0.0), Point::new(1.0, 0.0), Point::new(2.0, 0.0), 8);

        assert_eq!(points, vec![Point::new(0.0, 0.0), Point::new(2.0, 0.0)]);
    }

    #[test]
    fn polygon_helpers_cover_inside_boundary_and_separation() {
        let square = vec![
            Point::new(0.0, 0.0),
            Point::new(10.0, 0.0),
            Point::new(10.0, 10.0),
            Point::new(0.0, 10.0),
        ];
        assert!(polygon_contains(&square, &Point::new(5.0, 5.0)));
        assert!(polygon_contains(&square, &Point::new(0.0, 5.0)));
        assert!(!polygon_contains(&square, &Point::new(11.0, 5.0)));
        assert_eq!(polygon_distance(&square, &square), 0.0);
        assert_eq!(
            polygon_distance_to_path(&square, &[Point::new(11.0, 5.0), Point::new(12.0, 5.0)]),
            1.0
        );
    }

    #[test]
    fn zone_fills_are_filtered_by_layer() {
        let zone = BoardZone {
            id: Uuid::new_v4(),
            layers: vec![0, 31],
            fills: vec![ZoneFill {
                layer: Some(31),
                points: vec![Point::new(0.0, 0.0), Point::new(1.0, 0.0), Point::new(0.0, 1.0)],
                island: false,
            }],
            ..BoardZone::default()
        };

        assert_eq!(zone.filled_polygons(31).count(), 1);
        assert_eq!(zone.filled_polygons(0).count(), 0);
        assert!(ZoneKeepout::default().is_empty());
    }
}
