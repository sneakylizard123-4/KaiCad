//! Ratsnest: the shortest connection lines for each incomplete net.
//!
//! For every net, copper items (pads, tracks, arcs, vias and zone fills) are
//! grouped into clusters that touch on a shared copper layer. Each pair of
//! separate clusters adds one ratsnest line, chosen from a minimum spanning
//! tree over the cluster anchors. Pads are preferred anchors, then vias, then
//! track and arc ends, then zone fills, matching KiCad's ratsnest style.

use std::collections::HashMap;

use core::Point;
use uuid::Uuid;

use crate::board::{
    EdgeGrid, polygon_contains, polygon_distance, polygon_distance_to_path,
    polygon_distance_to_point, sample_arc,
};
use crate::{PcbDesign, Track};

/// Distance within which two copper shapes count as touching, in millimetres.
const CONNECT_EPSILON: f64 = 0.001;
/// Number of segments used to sample a copper arc for connectivity.
const ARC_SEGMENTS: usize = 16;

/// One ratsnest line between two unconnected copper clusters on the same net.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RatsnestLine {
    /// Net that still needs this connection.
    pub net_id: Uuid,
    /// Anchor point on the first cluster.
    pub from: Point,
    /// Anchor point on the second cluster.
    pub to: Point,
}

/// Unconnected connection lines for a whole board.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ratsnest {
    /// One line for each missing connection, ordered by net id.
    pub lines: Vec<RatsnestLine>,
}

impl Ratsnest {
    /// Number of missing connections, or zero when every net is routed.
    pub fn unconnected(&self) -> usize {
        self.lines.len()
    }

    /// Whether the board has no missing connections.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
}

/// Compute the ratsnest for `design`.
///
/// Only nets with an assigned net id are checked. Pads without copper, tracks
/// and arcs without a net, and keepout areas are ignored. A net with one
/// cluster, including a net with a single pad, adds no lines.
pub fn build_ratsnest(design: &PcbDesign) -> Ratsnest {
    let mut by_net = collect_items(design);
    let mut nets: Vec<(Uuid, Vec<Item>)> = by_net.drain().collect();
    nets.sort_by_key(|(net_id, _)| *net_id);

    let mut lines = Vec::new();
    for (net_id, items) in nets {
        if items.len() < 2 {
            continue;
        }
        let clusters = clusters_for(&items);
        if clusters.len() < 2 {
            continue;
        }
        add_spanning_lines(net_id, &clusters, &mut lines);
    }
    Ratsnest { lines }
}

/// One copper shape on one or more copper layers.
struct Item {
    layers: Vec<u16>,
    shape: Shape,
    bounds: [f64; 4],
    /// Priority of the anchors: lower values are preferred.
    rank: u8,
    /// Candidate line end points.
    anchors: Vec<Point>,
}

enum Shape {
    Pad(Vec<Point>),
    Path { path: Vec<Point>, half_width: f64 },
    Circle { center: Point, radius: f64 },
    Polygon(PolygonShape),
}

/// A zone fill polygon with a bounding box and spatial edge index.
///
/// Filled zones can have thousands of vertices. The edge grid keeps each
/// touch test near the queried copper instead of scanning every fill edge.
struct PolygonShape {
    points: Vec<Point>,
    bounds: [f64; 4],
    grid: Option<EdgeGrid>,
}

impl PolygonShape {
    fn new(points: Vec<Point>) -> Option<Self> {
        let bounds = points_bounds(&points)?;
        let grid = EdgeGrid::new(&points);
        Some(Self { points, bounds, grid })
    }

    fn contains(&self, point: &Point) -> bool {
        if !finite_point(point)
            || point.x < self.bounds[0]
            || point.x > self.bounds[2]
            || point.y < self.bounds[1]
            || point.y > self.bounds[3]
        {
            return false;
        }
        polygon_contains(&self.points, point)
    }

    /// Whether a point inside a copper circle touches this fill.
    fn touches_circle(&self, center: &Point, radius: f64) -> bool {
        if self.contains(center) {
            return true;
        }
        let Some(grid) = &self.grid else {
            return false;
        };
        let reach = radius.max(0.0) + CONNECT_EPSILON;
        grid.min_distance_to_point(center, reach) <= reach
    }

    /// Whether a copper path of `half_width` touches this fill.
    fn touches_path(&self, path: &[Point], half_width: f64) -> bool {
        if path.is_empty() {
            return false;
        }
        if path.iter().any(|point| self.contains(point)) {
            return true;
        }
        let Some(grid) = &self.grid else {
            return false;
        };
        let reach = half_width.max(0.0) + CONNECT_EPSILON;
        match path {
            [only] => grid.min_distance_to_point(only, reach) <= reach,
            _ => path.windows(2).any(|segment| {
                grid.min_distance_to_segment(&segment[0], &segment[1], reach) <= reach
            }),
        }
    }

    /// Whether a pad copper outline touches this fill.
    fn touches_outline(&self, outline: &[Point]) -> bool {
        if outline.iter().any(|point| self.contains(point)) {
            return true;
        }
        let Some(grid) = &self.grid else {
            return false;
        };
        if outline.len() < 2 {
            return false;
        }
        let reach = CONNECT_EPSILON;
        (0..outline.len()).any(|index| {
            let start = &outline[index];
            let end = &outline[(index + 1) % outline.len()];
            grid.min_distance_to_segment(start, end, reach) <= reach
        })
    }

    fn touches_polygon(&self, other: &PolygonShape) -> bool {
        if other.points.iter().any(|point| self.contains(point))
            || self.points.iter().any(|point| other.contains(point))
        {
            return true;
        }
        let Some(grid) = &self.grid else {
            return false;
        };
        let reach = CONNECT_EPSILON;
        (0..other.points.len()).any(|index| {
            let start = &other.points[index];
            let end = &other.points[(index + 1) % other.points.len()];
            grid.min_distance_to_segment(start, end, reach) <= reach
        })
    }
}

#[derive(Default)]
struct Cluster {
    anchors: Vec<(u8, Point)>,
}

impl Cluster {
    fn add(&mut self, item: &Item) {
        for point in &item.anchors {
            if point.x.is_finite() && point.y.is_finite() {
                self.anchors.push((item.rank, *point));
            }
        }
    }

    /// Keep only the best-priority anchors, without duplicate points.
    fn preferred_anchors(&self) -> Vec<Point> {
        let Some(best_rank) = self.anchors.iter().map(|(rank, _)| *rank).min() else {
            return Vec::new();
        };
        let mut points = Vec::new();
        for (rank, point) in &self.anchors {
            if *rank != best_rank {
                continue;
            }
            let duplicate = points.contains(point);
            if !duplicate {
                points.push(*point);
            }
        }
        points
    }
}

fn collect_items(design: &PcbDesign) -> HashMap<Uuid, Vec<Item>> {
    let copper = design.copper_layer_ids();
    let mut by_net: HashMap<Uuid, Vec<Item>> = HashMap::new();

    for pad in design.pad_copper() {
        let Some(net_id) = pad.net_id.filter(|id| !id.is_nil()) else {
            continue;
        };
        if !pad.has_valid_size()
            || !pad.has_valid_rotation()
            || pad.layers.is_empty()
            || pad.outline.len() < 3
        {
            continue;
        }
        let Some(bounds) = points_bounds(&pad.outline) else {
            continue;
        };
        by_net.entry(net_id).or_default().push(Item {
            layers: pad.layers,
            shape: Shape::Pad(pad.outline),
            bounds,
            rank: 0,
            anchors: vec![pad.center],
        });
    }

    for track in &design.tracks {
        let Some(item) = track_item(track) else {
            continue;
        };
        if track.net_id.is_nil() {
            continue;
        }
        by_net.entry(track.net_id).or_default().push(item);
    }

    for arc in &design.arcs {
        if arc.net_id.is_nil()
            || !arc.width.is_finite()
            || arc.width < 0.0
            || !finite_point(&arc.start)
            || !finite_point(&arc.mid)
            || !finite_point(&arc.end)
        {
            continue;
        }
        let path = sample_arc(arc.start, arc.mid, arc.end, ARC_SEGMENTS);
        let Some(item) = path_item(path, arc.width / 2.0, vec![arc.layer], 2) else {
            continue;
        };
        by_net.entry(arc.net_id).or_default().push(item);
    }

    for via in &design.vias {
        let Some(net_id) = via.net_id.filter(|id| !id.is_nil()) else {
            continue;
        };
        if !finite_point(&via.position)
            || !via.diameter.is_finite()
            || via.diameter <= 0.0
            || copper.is_empty()
        {
            continue;
        }
        let layers: Vec<u16> =
            copper.iter().copied().filter(|layer| design.via_covers_layer(via, *layer)).collect();
        if layers.is_empty() {
            continue;
        }
        let radius = via.diameter / 2.0;
        let Some(bounds) = circle_bounds(via.position, radius) else {
            continue;
        };
        by_net.entry(net_id).or_default().push(Item {
            layers,
            shape: Shape::Circle { center: via.position, radius },
            bounds,
            rank: 1,
            anchors: vec![via.position],
        });
    }

    for zone in &design.zones {
        if zone.is_keepout() {
            continue;
        }
        let Some(net_id) = zone.net_id.filter(|id| !id.is_nil()) else {
            continue;
        };
        for fill in &zone.fills {
            if fill.island || fill.points.len() < 3 {
                continue;
            }
            let layers: Vec<u16> = match fill.layer {
                Some(layer) => vec![layer],
                None => zone.layers.clone(),
            };
            if layers.is_empty() {
                continue;
            }
            let Some(bounds) = points_bounds(&fill.points) else {
                continue;
            };
            let anchor = polygon_center(&fill.points);
            let Some(polygon) = PolygonShape::new(fill.points.clone()) else {
                continue;
            };
            by_net.entry(net_id).or_default().push(Item {
                layers,
                shape: Shape::Polygon(polygon),
                bounds,
                rank: 3,
                anchors: vec![anchor],
            });
        }
    }

    by_net
}

fn track_item(track: &Track) -> Option<Item> {
    if !track.width.is_finite() || track.width < 0.0 {
        return None;
    }
    path_item(track.path.clone(), track.width / 2.0, vec![track.layer], 2)
}

fn path_item(path: Vec<Point>, half_width: f64, layers: Vec<u16>, rank: u8) -> Option<Item> {
    if path.is_empty() || path.iter().any(|point| !finite_point(point)) {
        return None;
    }
    let bounds = path_bounds(&path, half_width)?;
    let mut anchors = vec![path[0]];
    if let Some(last) = path.last() {
        if last != &path[0] {
            anchors.push(*last);
        }
    }
    Some(Item { layers, shape: Shape::Path { path, half_width }, bounds, rank, anchors })
}

fn clusters_for(items: &[Item]) -> Vec<Cluster> {
    let count = items.len();
    let mut parent: Vec<usize> = (0..count).collect();

    fn find(parent: &mut [usize], mut index: usize) -> usize {
        while parent[index] != index {
            parent[index] = parent[parent[index]];
            index = parent[index];
        }
        index
    }

    for left in 0..count {
        for right in (left + 1)..count {
            if !bounds_overlap(&items[left].bounds, &items[right].bounds)
                || !layers_overlap(&items[left].layers, &items[right].layers)
                || !shapes_touch(&items[left].shape, &items[right].shape)
            {
                continue;
            }
            let left_root = find(&mut parent, left);
            let right_root = find(&mut parent, right);
            if left_root != right_root {
                parent[right_root] = left_root;
            }
        }
    }

    let mut clusters: Vec<Cluster> = Vec::new();
    let mut cluster_by_root: HashMap<usize, usize> = HashMap::new();
    for (index, item) in items.iter().enumerate() {
        let root = find(&mut parent, index);
        let slot = *cluster_by_root.entry(root).or_insert_with(|| {
            clusters.push(Cluster::default());
            clusters.len() - 1
        });
        clusters[slot].add(item);
    }
    clusters
}

fn add_spanning_lines(net_id: Uuid, clusters: &[Cluster], lines: &mut Vec<RatsnestLine>) {
    let anchors: Vec<Vec<Point>> = clusters.iter().map(Cluster::preferred_anchors).collect();
    let count = clusters.len();
    let mut in_tree = vec![false; count];
    let mut best: Vec<Option<(f64, Point, Point)>> = vec![None; count];

    in_tree[0] = true;
    for index in 1..count {
        best[index] = nearest_pair(&anchors[0], &anchors[index]);
    }

    for _ in 1..count {
        let mut chosen: Option<usize> = None;
        for index in 0..count {
            if in_tree[index] {
                continue;
            }
            let Some((distance, _, _)) = best[index] else {
                continue;
            };
            let better = match chosen {
                None => true,
                Some(current) => match best[current] {
                    Some((current_distance, _, _)) => distance < current_distance,
                    None => true,
                },
            };
            if better {
                chosen = Some(index);
            }
        }
        let Some(chosen) = chosen else {
            break;
        };
        let Some((_, from, to)) = best[chosen] else {
            break;
        };
        in_tree[chosen] = true;
        lines.push(RatsnestLine { net_id, from, to });

        for index in 0..count {
            if in_tree[index] {
                continue;
            }
            let candidate = nearest_pair(&anchors[chosen], &anchors[index]);
            if let Some((distance, _, _)) = candidate
                && best[index].is_none_or(|(current, _, _)| distance < current)
            {
                best[index] = candidate;
            }
        }
    }
}

fn nearest_pair(left: &[Point], right: &[Point]) -> Option<(f64, Point, Point)> {
    let mut result: Option<(f64, Point, Point)> = None;
    for from in left {
        for to in right {
            let distance = from.distance_to(to);
            if !distance.is_finite() {
                continue;
            }
            if result.is_none_or(|(current, _, _)| distance < current) {
                result = Some((distance, *from, *to));
            }
        }
    }
    result
}

fn bounds_overlap(first: &[f64; 4], second: &[f64; 4]) -> bool {
    first[0] <= second[2] + CONNECT_EPSILON
        && second[0] <= first[2] + CONNECT_EPSILON
        && first[1] <= second[3] + CONNECT_EPSILON
        && second[1] <= first[3] + CONNECT_EPSILON
}

fn layers_overlap(first: &[u16], second: &[u16]) -> bool {
    first.iter().any(|layer| second.contains(layer))
}

fn shapes_touch(first: &Shape, second: &Shape) -> bool {
    let distance = shape_distance(first, second);
    distance.is_finite() && distance <= CONNECT_EPSILON
}

/// Distance between the copper edges of two shapes; zero or less means touch.
fn shape_distance(first: &Shape, second: &Shape) -> f64 {
    match (first, second) {
        (Shape::Pad(a), Shape::Pad(b)) => polygon_distance(a, b),
        (Shape::Pad(pad), Shape::Path { path, half_width }) => {
            polygon_distance_to_path(pad, path) - half_width
        }
        (Shape::Path { path, half_width }, Shape::Pad(pad)) => {
            polygon_distance_to_path(pad, path) - half_width
        }
        (Shape::Pad(pad), Shape::Circle { center, radius }) => {
            polygon_distance_to_point(pad, center) - radius
        }
        (Shape::Circle { center, radius }, Shape::Pad(pad)) => {
            polygon_distance_to_point(pad, center) - radius
        }
        (Shape::Pad(pad), Shape::Polygon(polygon)) | (Shape::Polygon(polygon), Shape::Pad(pad)) => {
            if polygon.touches_outline(pad) {
                0.0
            } else {
                f64::INFINITY
            }
        }
        (
            Shape::Path { path: a, half_width: first_half },
            Shape::Path { path: b, half_width: second_half },
        ) => path_path_distance(a, b) - (first_half + second_half),
        (Shape::Path { path, half_width }, Shape::Circle { center, radius }) => {
            path_point_distance(path, center) - half_width - radius
        }
        (Shape::Circle { center, radius }, Shape::Path { path, half_width }) => {
            path_point_distance(path, center) - half_width - radius
        }
        (Shape::Path { path, half_width }, Shape::Polygon(polygon))
        | (Shape::Polygon(polygon), Shape::Path { path, half_width }) => {
            if polygon.touches_path(path, *half_width) { 0.0 } else { f64::INFINITY }
        }
        (
            Shape::Circle { center: a, radius: first_radius },
            Shape::Circle { center: b, radius: second_radius },
        ) => a.distance_to(b) - (first_radius + second_radius),
        (Shape::Circle { center, radius }, Shape::Polygon(polygon))
        | (Shape::Polygon(polygon), Shape::Circle { center, radius }) => {
            if polygon.touches_circle(center, *radius) { 0.0 } else { f64::INFINITY }
        }
        (Shape::Polygon(a), Shape::Polygon(b)) => {
            if a.touches_polygon(b) {
                0.0
            } else {
                f64::INFINITY
            }
        }
    }
}

fn path_point_distance(path: &[Point], point: &Point) -> f64 {
    match path {
        [] => f64::INFINITY,
        [only] => point.distance_to(only),
        _ => path
            .windows(2)
            .map(|segment| point.distance_to_segment(&segment[0], &segment[1]))
            .fold(f64::INFINITY, f64::min),
    }
}

fn path_path_distance(first: &[Point], second: &[Point]) -> f64 {
    match (first, second) {
        ([], _) | (_, []) => f64::INFINITY,
        ([a], [b]) => a.distance_to(b),
        ([point], _) => path_point_distance(second, point),
        (_, [point]) => path_point_distance(first, point),
        _ => {
            let mut distance = f64::INFINITY;
            for first_segment in first.windows(2) {
                for second_segment in second.windows(2) {
                    distance = distance.min(core::geometry::segment_distance(
                        &first_segment[0],
                        &first_segment[1],
                        &second_segment[0],
                        &second_segment[1],
                    ));
                }
            }
            distance
        }
    }
}

fn points_bounds(points: &[Point]) -> Option<[f64; 4]> {
    if points.is_empty() || points.iter().any(|point| !finite_point(point)) {
        return None;
    }
    let mut bounds = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for point in points {
        bounds[0] = bounds[0].min(point.x);
        bounds[1] = bounds[1].min(point.y);
        bounds[2] = bounds[2].max(point.x);
        bounds[3] = bounds[3].max(point.y);
    }
    Some(bounds)
}

fn path_bounds(path: &[Point], half_width: f64) -> Option<[f64; 4]> {
    let mut bounds = points_bounds(path)?;
    let half = half_width.max(0.0);
    bounds[0] -= half;
    bounds[1] -= half;
    bounds[2] += half;
    bounds[3] += half;
    Some(bounds)
}

fn circle_bounds(center: Point, radius: f64) -> Option<[f64; 4]> {
    if !finite_point(&center) || !radius.is_finite() || radius < 0.0 {
        return None;
    }
    Some([center.x - radius, center.y - radius, center.x + radius, center.y + radius])
}

fn polygon_center(points: &[Point]) -> Point {
    let mut x = 0.0;
    let mut y = 0.0;
    for point in points {
        x += point.x;
        y += point.y;
    }
    let count = points.len().max(1) as f64;
    Point::new(x / count, y / count)
}

fn finite_point(point: &Point) -> bool {
    point.x.is_finite() && point.y.is_finite()
}

#[cfg(test)]
mod tests {
    use super::build_ratsnest;
    use crate::board::{BoardZone, ZoneFill};
    use crate::footprint::{Footprint, PadPosition, PadType};
    use crate::{PcbDesign, Track};
    use core::{LayerKind, PcbLayer, Point};
    use uuid::Uuid;

    fn board() -> PcbDesign {
        PcbDesign {
            layers: vec![
                PcbLayer::new(0, "F.Cu", LayerKind::Copper),
                PcbLayer::new(31, "B.Cu", LayerKind::Copper),
            ],
            ..PcbDesign::default()
        }
    }

    fn pad_footprint(
        reference: &str,
        position: Point,
        pad_type: PadType,
        layer: &str,
        net_id: Uuid,
    ) -> Footprint {
        Footprint {
            id: Uuid::new_v4(),
            name: "test".to_string(),
            reference_designator: reference.to_string(),
            layer: layer.to_string(),
            position,
            pad_positions: vec![PadPosition {
                number: "1".to_string(),
                pad_type,
                width: 1.0,
                height: 1.0,
                net_id: Some(net_id),
                ..PadPosition::default()
            }],
            ..Footprint::default()
        }
    }

    #[test]
    fn two_unconnected_pads_add_one_line() {
        let net = Uuid::from_u128(1);
        let design = PcbDesign {
            footprints: vec![
                pad_footprint("R1", Point::new(0.0, 0.0), PadType::SurfaceMount, "F.Cu", net),
                pad_footprint("R2", Point::new(5.0, 0.0), PadType::SurfaceMount, "F.Cu", net),
            ],
            ..board()
        };

        let ratsnest = build_ratsnest(&design);

        assert_eq!(ratsnest.unconnected(), 1);
        let line = ratsnest.lines[0];
        assert_eq!(line.net_id, net);
        assert_eq!(line.from, Point::new(0.0, 0.0));
        assert_eq!(line.to, Point::new(5.0, 0.0));
    }

    #[test]
    fn track_on_the_same_layer_connects_pads() {
        let net = Uuid::from_u128(2);
        let footprint = |reference: &str, x: f64| {
            pad_footprint(reference, Point::new(x, 0.0), PadType::SurfaceMount, "F.Cu", net)
        };
        let track = Track {
            id: Uuid::new_v4(),
            net_id: net,
            layer: 0,
            width: 0.25,
            path: vec![Point::new(0.0, 0.0), Point::new(5.0, 0.0)],
        };
        let design = PcbDesign {
            footprints: vec![footprint("R1", 0.0), footprint("R2", 5.0)],
            tracks: vec![track],
            ..board()
        };

        assert!(build_ratsnest(&design).is_empty());

        let mut unconnected = design.clone();
        unconnected.tracks.clear();
        assert_eq!(build_ratsnest(&unconnected).unconnected(), 1);
    }

    #[test]
    fn different_footprint_sides_need_a_via_and_shared_layer() {
        let net = Uuid::from_u128(3);
        let mut design = PcbDesign {
            footprints: vec![
                pad_footprint("R1", Point::new(0.0, 0.0), PadType::SurfaceMount, "F.Cu", net),
                pad_footprint("R2", Point::new(5.0, 0.0), PadType::SurfaceMount, "B.Cu", net),
            ],
            tracks: vec![Track {
                id: Uuid::new_v4(),
                net_id: net,
                layer: 31,
                width: 0.25,
                path: vec![Point::new(0.0, 0.0), Point::new(5.0, 0.0)],
            }],
            ..board()
        };

        assert_eq!(build_ratsnest(&design).unconnected(), 1);

        design.vias.push(crate::Via {
            id: Uuid::new_v4(),
            net_id: Some(net),
            position: Point::new(0.0, 0.0),
            layer_start: 0,
            layer_end: 31,
            diameter: 0.6,
            drill: 0.3,
        });
        assert!(build_ratsnest(&design).is_empty());
    }

    #[test]
    fn filled_zone_connects_same_net_pads_only() {
        let net = Uuid::from_u128(4);
        let other = Uuid::from_u128(5);
        let zone = |net_id: Uuid| BoardZone {
            id: Uuid::new_v4(),
            net_id: Some(net_id),
            layers: vec![0],
            polygons: vec![vec![
                Point::new(-5.0, -5.0),
                Point::new(10.0, -5.0),
                Point::new(10.0, 5.0),
                Point::new(-5.0, 5.0),
            ]],
            fills: vec![ZoneFill {
                layer: Some(0),
                points: vec![
                    Point::new(-5.0, -5.0),
                    Point::new(10.0, -5.0),
                    Point::new(10.0, 5.0),
                    Point::new(-5.0, 5.0),
                ],
                island: false,
            }],
            ..BoardZone::default()
        };
        let pads = || {
            vec![
                pad_footprint("R1", Point::new(0.0, 0.0), PadType::SurfaceMount, "F.Cu", net),
                pad_footprint("R2", Point::new(5.0, 0.0), PadType::SurfaceMount, "F.Cu", net),
            ]
        };

        let connected = PcbDesign { footprints: pads(), zones: vec![zone(net)], ..board() };
        assert!(build_ratsnest(&connected).is_empty());

        let wrong_net = PcbDesign { footprints: pads(), zones: vec![zone(other)], ..board() };
        assert_eq!(build_ratsnest(&wrong_net).unconnected(), 1);
    }

    #[test]
    fn three_pads_need_two_lines_along_the_shortest_pairs() {
        let net = Uuid::from_u128(6);
        let design = PcbDesign {
            footprints: vec![
                pad_footprint("R1", Point::new(0.0, 0.0), PadType::SurfaceMount, "F.Cu", net),
                pad_footprint("R2", Point::new(10.0, 0.0), PadType::SurfaceMount, "F.Cu", net),
                pad_footprint("R3", Point::new(5.0, 0.0), PadType::SurfaceMount, "F.Cu", net),
            ],
            ..board()
        };

        let ratsnest = build_ratsnest(&design);

        assert_eq!(ratsnest.unconnected(), 2);
        let length: f64 = ratsnest.lines.iter().map(|line| line.from.distance_to(&line.to)).sum();
        assert!((length - 10.0).abs() < 1e-9);
        assert!(ratsnest.lines.iter().all(|line| line.net_id == net));
    }

    #[test]
    fn single_pad_and_unassigned_items_add_no_lines() {
        let net = Uuid::from_u128(7);
        let design = PcbDesign {
            footprints: vec![pad_footprint(
                "R1",
                Point::new(0.0, 0.0),
                PadType::SurfaceMount,
                "F.Cu",
                net,
            )],
            tracks: vec![Track {
                id: Uuid::new_v4(),
                net_id: Uuid::nil(),
                layer: 0,
                width: 0.25,
                path: vec![Point::new(0.0, 0.0), Point::new(5.0, 0.0)],
            }],
            ..board()
        };

        assert!(build_ratsnest(&design).is_empty());
    }
}
