//! Deterministic copper zone pouring.
//!
//! A pour rasterizes each copper zone outline on a fixed grid, removes cells
//! that are not fully inside the zone and board outlines or that violate
//! keepouts, higher-priority fills or copper clearance to other nets, then
//! writes the remaining cells as filled copper polygons. Same-net copper
//! connects directly, or through four-axis thermal spokes on pads and vias;
//! unanchored islands are removed according to the zone mode. Adjacent rows
//! with the same run merge into one rectangle. Retained `filled_polygon`
//! source data is replaced by an actual pour, not reported as an existing
//! fill.

use std::collections::{BTreeMap, BTreeSet};

use core::Point;
use uuid::Uuid;

use crate::board::{
    EdgeGrid, IslandRemoval, ZoneFill, polygon_contains, polygon_distance_to_point,
};
use crate::{BoardZone, PadCopper, PcbDesign, sample_arc};

/// Default pour grid pitch in millimetres.
pub const DEFAULT_POUR_PITCH_MM: f64 = 0.25;

/// Upper bound on grid cells processed for one zone polygon bounding box.
const MAX_POUR_CELLS: usize = 400_000;

/// Arc segments used for pour obstacles and anchors.
///
/// This is finer than the DRC sampling so fills stay outside the sampled arc
/// clearance check.
const ARC_POUR_SEGMENTS: usize = 64;

/// Pour grid settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PourConfig {
    /// Grid cell pitch in millimetres.
    pub pitch: f64,
}

impl Default for PourConfig {
    fn default() -> Self {
        Self { pitch: DEFAULT_POUR_PITCH_MM }
    }
}

/// Why a zone pour could not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PourError {
    /// The grid pitch is not finite and positive.
    InvalidPitch,
    /// The board outline has a non-finite coordinate.
    InvalidOutline,
    /// One zone layer needs more grid cells than the pour allows.
    TooManyCells {
        /// Zone whose bounding box is too large.
        zone: Uuid,
        /// Number of cells required.
        cells: usize,
    },
}

impl std::fmt::Display for PourError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidPitch => write!(formatter, "pour pitch must be finite and positive"),
            Self::InvalidOutline => write!(formatter, "board outline has a non-finite coordinate"),
            Self::TooManyCells { zone, cells } => {
                write!(formatter, "zone {zone} needs {cells} pour cells; use a larger pitch")
            }
        }
    }
}

impl std::error::Error for PourError {}

/// Repour every copper zone and replace its fills.
///
/// Higher-priority zones pour first and later zones clear around their fills on
/// the same layer. Keepout zones block cells whose `copper_pour` flag is set.
/// Returns the number of zones that received at least one filled polygon.
/// Imported fills on every zone are discarded and recomputed.
pub fn fill_zones(design: &mut PcbDesign, config: PourConfig) -> Result<usize, PourError> {
    if !config.pitch.is_finite() || config.pitch <= 0.0 {
        return Err(PourError::InvalidPitch);
    }
    let outline_active = design.outline.points.len() >= 3;
    if outline_active
        && design.outline.points.iter().any(|point| !point.x.is_finite() || !point.y.is_finite())
    {
        return Err(PourError::InvalidOutline);
    }
    let outline = design.outline.points.clone();

    let mut order: Vec<usize> = design
        .zones
        .iter()
        .enumerate()
        .filter(|(_, zone)| zone.keepout.is_none())
        .map(|(index, _)| index)
        .collect();
    order.sort_by(|left, right| {
        let first = &design.zones[*left];
        let second = &design.zones[*right];
        second
            .priority
            .cmp(&first.priority)
            .then_with(|| first.id.to_string().cmp(&second.id.to_string()))
    });

    let mut poured: Vec<(usize, Vec<ZoneFill>)> = Vec::new();
    let mut finished: Vec<(Uuid, Option<Uuid>, u16, Vec<ZoneFill>)> = Vec::new();
    // Pads are shared by every zone and layer instead of rebuilding them per cell.
    let pads = design.pad_copper();

    for index in order {
        let zone = &design.zones[index];
        let mut fills = Vec::new();
        let Some(zone_net) = zone.net_id else {
            poured.push((index, fills));
            continue;
        };
        if zone.polygons.is_empty() || zone.layers.is_empty() {
            poured.push((index, fills));
            continue;
        }
        let copper_layers: BTreeSet<u16> = zone.layers.iter().copied().collect();
        for layer in copper_layers {
            if !design.layers.iter().any(|candidate| candidate.id == layer && candidate.is_copper())
            {
                continue;
            }
            let layer_fills = pour_layer(
                design,
                &pads,
                zone,
                zone_net,
                layer,
                &outline,
                outline_active,
                &finished,
                config.pitch,
            )?;
            finished.push((zone.id, Some(zone_net), layer, layer_fills.clone()));
            fills.extend(layer_fills);
        }
        poured.push((index, fills));
    }

    for (index, fills) in poured {
        design.zones[index].fills = fills;
    }
    let mut count = 0usize;
    for zone in &mut design.zones {
        if zone.keepout.is_some() {
            zone.fills.clear();
            continue;
        }
        if !zone.fills.is_empty() {
            count += 1;
        }
    }
    Ok(count)
}

#[derive(Debug, Clone, Copy)]
struct Bounds4 {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

impl Bounds4 {
    fn from_points(points: &[Point]) -> Option<Self> {
        let mut bounds = Self {
            min_x: f64::INFINITY,
            min_y: f64::INFINITY,
            max_x: f64::NEG_INFINITY,
            max_y: f64::NEG_INFINITY,
        };
        if points.is_empty() {
            return None;
        }
        for point in points {
            if !point.x.is_finite() || !point.y.is_finite() {
                return None;
            }
            bounds.min_x = bounds.min_x.min(point.x);
            bounds.min_y = bounds.min_y.min(point.y);
            bounds.max_x = bounds.max_x.max(point.x);
            bounds.max_y = bounds.max_y.max(point.y);
        }
        Some(bounds)
    }

    fn from_point(point: Point) -> Option<Self> {
        if !point.x.is_finite() || !point.y.is_finite() {
            return None;
        }
        Some(Self { min_x: point.x, min_y: point.y, max_x: point.x, max_y: point.y })
    }

    fn contains(&self, x: f64, y: f64, margin: f64) -> bool {
        x >= self.min_x - margin
            && x <= self.max_x + margin
            && y >= self.min_y - margin
            && y <= self.max_y + margin
    }
}

enum ObstacleShape {
    Segments(Vec<(Point, Point)>),
    Point { center: Point },
    Polygon(Vec<Point>),
}

/// A foreign copper shape and the precomputed distance at which it blocks a
/// cell. Bounds reject most cells before any distance math runs.
struct Obstacle {
    bounds: Bounds4,
    threshold: f64,
    shape: ObstacleShape,
}

impl Obstacle {
    fn blocks(&self, x: f64, y: f64) -> bool {
        if !self.bounds.contains(x, y, self.threshold) {
            return false;
        }
        let point = Point::new(x, y);
        match &self.shape {
            ObstacleShape::Segments(segments) => segments
                .iter()
                .any(|(start, end)| point.distance_to_segment(start, end) <= self.threshold),
            ObstacleShape::Point { center } => center.distance_to(&point) <= self.threshold,
            ObstacleShape::Polygon(points) => {
                polygon_distance_to_point(points, &point) <= self.threshold
            }
        }
    }
}

fn path_obstacle(path: &[Point], threshold: f64) -> Option<Obstacle> {
    let bounds = Bounds4::from_points(path)?;
    if path.len() == 1 {
        return Some(Obstacle {
            bounds,
            threshold,
            shape: ObstacleShape::Point { center: path[0] },
        });
    }
    let segments: Vec<(Point, Point)> =
        path.windows(2).map(|window| (window[0], window[1])).collect();
    if segments.is_empty() {
        return None;
    }
    Some(Obstacle { bounds, threshold, shape: ObstacleShape::Segments(segments) })
}

fn polygon_obstacle(points: &[Point], threshold: f64) -> Option<Obstacle> {
    if points.len() < 3 {
        return None;
    }
    let bounds = Bounds4::from_points(points)?;
    Some(Obstacle { bounds, threshold, shape: ObstacleShape::Polygon(points.to_vec()) })
}

fn point_obstacle(center: Point, threshold: f64) -> Option<Obstacle> {
    let bounds = Bounds4::from_point(center)?;
    Some(Obstacle { bounds, threshold, shape: ObstacleShape::Point { center } })
}

enum ThermalShape {
    Circle { center: Point, radius: f64, bounds: Bounds4 },
    Polygon { points: Vec<Point>, center: Point, bounds: Bounds4 },
}

impl ThermalShape {
    fn center(&self) -> Point {
        match self {
            Self::Circle { center, .. } | Self::Polygon { center, .. } => *center,
        }
    }

    fn bounds(&self) -> Bounds4 {
        match self {
            Self::Circle { bounds, .. } | Self::Polygon { bounds, .. } => *bounds,
        }
    }

    fn distance(&self, point: &Point) -> f64 {
        match self {
            Self::Circle { center, radius, .. } => center.distance_to(point) - radius,
            Self::Polygon { points, .. } => polygon_distance_to_point(points, point),
        }
    }
}

/// Same-net copper that receives a thermal-relief cutout around it.
struct Thermal {
    shape: ThermalShape,
    gap: f64,
    bridge: f64,
}

fn thermal_blocked(thermals: &[Thermal], x: f64, y: f64, half_diagonal: f64) -> bool {
    let point = Point::new(x, y);
    for thermal in thermals {
        let reach = thermal.gap + half_diagonal;
        if !thermal.shape.bounds().contains(x, y, reach) {
            continue;
        }
        if thermal.shape.distance(&point) > reach {
            continue;
        }
        let center = thermal.shape.center();
        let spoke = (x - center.x).abs() <= thermal.bridge / 2.0 + half_diagonal
            || (y - center.y).abs() <= thermal.bridge / 2.0 + half_diagonal;
        if !spoke {
            return true;
        }
    }
    false
}

enum AnchorShape {
    Point { center: Point },
    Path { segments: Vec<(Point, Point)> },
    Polygon { points: Vec<Point> },
}

/// Same-net copper that keeps a connected fill region from being an island.
struct Anchor {
    bounds: Bounds4,
    threshold: f64,
    shape: AnchorShape,
}

impl Anchor {
    fn covers(&self, x: f64, y: f64) -> bool {
        if !self.bounds.contains(x, y, self.threshold) {
            return false;
        }
        let point = Point::new(x, y);
        match &self.shape {
            AnchorShape::Point { center } => center.distance_to(&point) <= self.threshold,
            AnchorShape::Path { segments } => segments
                .iter()
                .any(|(start, end)| point.distance_to_segment(start, end) <= self.threshold),
            AnchorShape::Polygon { points } => {
                polygon_distance_to_point(points, &point) <= self.threshold
            }
        }
    }
}

fn path_anchor(path: &[Point], threshold: f64) -> Option<Anchor> {
    let bounds = Bounds4::from_points(path)?;
    if path.len() == 1 {
        return Some(Anchor { bounds, threshold, shape: AnchorShape::Point { center: path[0] } });
    }
    let segments: Vec<(Point, Point)> =
        path.windows(2).map(|window| (window[0], window[1])).collect();
    if segments.is_empty() {
        return None;
    }
    Some(Anchor { bounds, threshold, shape: AnchorShape::Path { segments } })
}

fn polygon_anchor(points: &[Point], threshold: f64) -> Option<Anchor> {
    if points.len() < 3 {
        return None;
    }
    let bounds = Bounds4::from_points(points)?;
    Some(Anchor { bounds, threshold, shape: AnchorShape::Polygon { points: points.to_vec() } })
}

fn point_anchor(center: Point, threshold: f64) -> Option<Anchor> {
    let bounds = Bounds4::from_point(center)?;
    Some(Anchor { bounds, threshold, shape: AnchorShape::Point { center } })
}

struct CellContext<'a> {
    polygons: &'a [(&'a [Point], Bounds4)],
    outline: Option<(&'a EdgeGrid, Bounds4)>,
    keepouts: &'a [Obstacle],
    obstacles: &'a [Obstacle],
    thermals: &'a [Thermal],
    half: f64,
    half_diagonal: f64,
    edge_clearance: f64,
}

fn cell_is_free(context: &CellContext<'_>, x: f64, y: f64) -> bool {
    let center = Point::new(x, y);
    let corners = [
        Point::new(x - context.half, y - context.half),
        Point::new(x + context.half, y - context.half),
        Point::new(x + context.half, y + context.half),
        Point::new(x - context.half, y + context.half),
    ];
    let inside_zone = |point: Point| {
        context.polygons.iter().any(|(polygon, bounds)| {
            bounds.contains(point.x, point.y, 0.0) && polygon_contains(polygon, &point)
        })
    };
    if !inside_zone(center) || !corners.iter().all(|corner| inside_zone(*corner)) {
        return false;
    }
    if let Some((grid, bounds)) = context.outline {
        if !bounds.contains(x, y, 0.0) {
            return false;
        }
        if !outline_active_contains(grid.edges(), &center, &corners) {
            return false;
        }
        if context.edge_clearance > 0.0
            && grid.min_distance_to_rect(
                corners[0].x,
                corners[0].y,
                corners[2].x,
                corners[2].y,
                context.edge_clearance,
            ) < context.edge_clearance - 1e-9
        {
            return false;
        }
    }
    if context.keepouts.iter().any(|obstacle| obstacle.blocks(x, y)) {
        return false;
    }
    if context.obstacles.iter().any(|obstacle| obstacle.blocks(x, y)) {
        return false;
    }
    !thermal_blocked(context.thermals, x, y, context.half_diagonal)
}

fn mark_anchor_mask(
    anchors: &[Anchor],
    origin_x: f64,
    origin_y: f64,
    columns: usize,
    rows: usize,
    pitch: f64,
) -> Vec<bool> {
    let mut mask = vec![false; columns.saturating_mul(rows)];
    if columns == 0 || rows == 0 {
        return mask;
    }
    for anchor in anchors {
        let min_col =
            ((anchor.bounds.min_x - anchor.threshold - origin_x) / pitch - 0.5).ceil().max(0.0);
        let max_col = ((anchor.bounds.max_x + anchor.threshold - origin_x) / pitch - 0.5)
            .floor()
            .min((columns - 1) as f64);
        let min_row =
            ((anchor.bounds.min_y - anchor.threshold - origin_y) / pitch - 0.5).ceil().max(0.0);
        let max_row = ((anchor.bounds.max_y + anchor.threshold - origin_y) / pitch - 0.5)
            .floor()
            .min((rows - 1) as f64);
        if min_col > max_col || min_row > max_row {
            continue;
        }
        for row in min_row as usize..=max_row as usize {
            let y = origin_y + (row as f64 + 0.5) * pitch;
            for column in min_col as usize..=max_col as usize {
                let x = origin_x + (column as f64 + 0.5) * pitch;
                if anchor.covers(x, y) {
                    mask[row * columns + column] = true;
                }
            }
        }
    }
    mask
}

fn remove_islands(
    free: &mut [bool],
    anchor_mask: &[bool],
    columns: usize,
    rows: usize,
    pitch: f64,
    mode: IslandRemoval,
) {
    if columns == 0 || rows == 0 {
        return;
    }
    let mut visited = vec![false; free.len()];
    let mut stack = Vec::new();
    for start in 0..free.len() {
        if !free[start] || visited[start] {
            continue;
        }
        visited[start] = true;
        stack.push(start);
        let mut component = Vec::new();
        let mut anchored = false;
        while let Some(index) = stack.pop() {
            component.push(index);
            if anchor_mask.get(index).copied().unwrap_or(false) {
                anchored = true;
            }
            let column = index % columns;
            let row = index / columns;
            let mut push = |neighbor: usize| {
                if free[neighbor] && !visited[neighbor] {
                    visited[neighbor] = true;
                    stack.push(neighbor);
                }
            };
            if column > 0 {
                push(index - 1);
            }
            if column + 1 < columns {
                push(index + 1);
            }
            if row > 0 {
                push(index - columns);
            }
            if row + 1 < rows {
                push(index + columns);
            }
        }
        let area = component.len() as f64 * pitch * pitch;
        let keep = match mode {
            IslandRemoval::Never => true,
            IslandRemoval::Always => anchored,
            IslandRemoval::BelowArea { area_min } => anchored || area >= area_min,
        };
        if !keep {
            for index in component {
                free[index] = false;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn pour_layer(
    design: &PcbDesign,
    pads: &[PadCopper],
    zone: &BoardZone,
    zone_net: Uuid,
    layer: u16,
    outline: &[Point],
    outline_active: bool,
    finished: &[(Uuid, Option<Uuid>, u16, Vec<ZoneFill>)],
    pitch: f64,
) -> Result<Vec<ZoneFill>, PourError> {
    let polygons: Vec<&[Point]> =
        zone.polygons.iter().map(Vec::as_slice).filter(|polygon| polygon.len() >= 3).collect();
    if polygons.is_empty() {
        return Ok(Vec::new());
    }
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for polygon in &polygons {
        for point in *polygon {
            if !point.x.is_finite() || !point.y.is_finite() {
                return Ok(Vec::new());
            }
            min_x = min_x.min(point.x);
            min_y = min_y.min(point.y);
            max_x = max_x.max(point.x);
            max_y = max_y.max(point.y);
        }
    }
    let origin_x = (min_x / pitch).floor() * pitch;
    let origin_y = (min_y / pitch).floor() * pitch;
    let columns = ((max_x - origin_x) / pitch).ceil().max(0.0) as usize;
    let rows = ((max_y - origin_y) / pitch).ceil().max(0.0) as usize;
    let cells = columns.saturating_mul(rows);
    if cells > MAX_POUR_CELLS {
        return Err(PourError::TooManyCells { zone: zone.id, cells });
    }
    if columns == 0 || rows == 0 {
        return Ok(Vec::new());
    }

    let half = pitch / 2.0;
    let half_diagonal = pitch * std::f64::consts::SQRT_2 / 2.0;
    let polygon_shapes: Vec<(&[Point], Bounds4)> = polygons
        .iter()
        .filter_map(|polygon| Bounds4::from_points(polygon).map(|bounds| (*polygon, bounds)))
        .collect();
    let outline_edges: Option<(EdgeGrid, Bounds4)> = if outline_active {
        let bounds = Bounds4::from_points(outline).expect("outline finiteness checked above");
        let grid = EdgeGrid::new(outline).expect("outline finiteness checked above");
        Some((grid, bounds))
    } else {
        None
    };

    let keepouts: Vec<Obstacle> = design
        .zones
        .iter()
        .filter(|other| {
            other.id != zone.id
                && other.keepout.as_ref().is_some_and(|keepout| keepout.copper_pour)
                && other.layers.contains(&layer)
                && !other.polygons.is_empty()
        })
        .flat_map(|other| {
            other.polygons.iter().filter_map(|polygon| polygon_obstacle(polygon, half_diagonal))
        })
        .collect();

    let rules = &design.rules;
    let mut obstacles = Vec::new();
    for track in &design.tracks {
        if track.layer != layer
            || track.net_id == zone_net
            || !track.width.is_finite()
            || track.width <= 0.0
        {
            continue;
        }
        let clearance =
            design.effective_clearance(rules, Some(zone_net), Some(track.net_id), Some(layer));
        if let Some(obstacle) =
            path_obstacle(&track.path, clearance + half_diagonal + track.width / 2.0)
        {
            obstacles.push(obstacle);
        }
    }
    for arc in &design.arcs {
        if arc.layer != layer
            || arc.net_id == zone_net
            || !arc.width.is_finite()
            || arc.width <= 0.0
        {
            continue;
        }
        let clearance =
            design.effective_clearance(rules, Some(zone_net), Some(arc.net_id), Some(layer));
        let path = sample_arc(arc.start, arc.mid, arc.end, ARC_POUR_SEGMENTS);
        if let Some(obstacle) = path_obstacle(&path, clearance + half_diagonal + arc.width / 2.0) {
            obstacles.push(obstacle);
        }
    }
    for via in &design.vias {
        if !design.via_covers_layer(via, layer)
            || via.net_id == Some(zone_net)
            || !via.diameter.is_finite()
            || via.diameter <= 0.0
        {
            continue;
        }
        let clearance = design.effective_clearance(rules, Some(zone_net), via.net_id, Some(layer));
        if let Some(obstacle) =
            point_obstacle(via.position, clearance + half_diagonal + via.diameter / 2.0)
        {
            obstacles.push(obstacle);
        }
    }
    for pad in pads {
        if !pad.layers.contains(&layer) || pad.net_id == Some(zone_net) || pad.outline.len() < 3 {
            continue;
        }
        let clearance = design.effective_clearance(rules, Some(zone_net), pad.net_id, Some(layer));
        if let Some(obstacle) = polygon_obstacle(&pad.outline, clearance + half_diagonal) {
            obstacles.push(obstacle);
        }
    }
    for (other_id, other_net, other_layer, other_fills) in finished {
        if *other_id == zone.id || *other_layer != layer || *other_net == Some(zone_net) {
            continue;
        }
        let clearance = design.effective_clearance(rules, Some(zone_net), *other_net, Some(layer));
        for fill in other_fills {
            if let Some(obstacle) = polygon_obstacle(&fill.points, clearance + half_diagonal) {
                obstacles.push(obstacle);
            }
        }
    }

    let thermals = if let Some(gap) = zone.thermal_gap.filter(|gap| gap.is_finite() && *gap > 0.0) {
        let bridge = zone
            .thermal_bridge_width
            .filter(|width| width.is_finite() && *width > 0.0)
            .unwrap_or(0.5);
        let mut thermals = Vec::new();
        for pad in pads {
            if pad.net_id != Some(zone_net) || !pad.layers.contains(&layer) || pad.outline.len() < 3
            {
                continue;
            }
            if let Some(bounds) = Bounds4::from_points(&pad.outline) {
                thermals.push(Thermal {
                    shape: ThermalShape::Polygon {
                        points: pad.outline.clone(),
                        center: pad.center,
                        bounds,
                    },
                    gap,
                    bridge,
                });
            }
        }
        for via in &design.vias {
            if via.net_id != Some(zone_net)
                || !design.via_covers_layer(via, layer)
                || !via.diameter.is_finite()
                || via.diameter <= 0.0
            {
                continue;
            }
            let radius = via.diameter / 2.0;
            if via.position.x.is_finite() && via.position.y.is_finite() {
                let bounds = Bounds4 {
                    min_x: via.position.x - radius,
                    min_y: via.position.y - radius,
                    max_x: via.position.x + radius,
                    max_y: via.position.y + radius,
                };
                thermals.push(Thermal {
                    shape: ThermalShape::Circle { center: via.position, radius, bounds },
                    gap,
                    bridge,
                });
            }
        }
        thermals
    } else {
        Vec::new()
    };

    let anchors = if zone.island_removal == IslandRemoval::Never {
        Vec::new()
    } else {
        let mut anchors = Vec::new();
        for pad in pads {
            if pad.net_id != Some(zone_net) || !pad.layers.contains(&layer) || pad.outline.len() < 3
            {
                continue;
            }
            if let Some(anchor) = polygon_anchor(&pad.outline, half_diagonal) {
                anchors.push(anchor);
            }
        }
        for via in &design.vias {
            if via.net_id != Some(zone_net)
                || !design.via_covers_layer(via, layer)
                || !via.diameter.is_finite()
                || via.diameter <= 0.0
            {
                continue;
            }
            if let Some(anchor) = point_anchor(via.position, half_diagonal + via.diameter / 2.0) {
                anchors.push(anchor);
            }
        }
        for track in &design.tracks {
            if track.layer != layer
                || track.net_id != zone_net
                || !track.width.is_finite()
                || track.width <= 0.0
            {
                continue;
            }
            if let Some(anchor) = path_anchor(&track.path, half_diagonal + track.width / 2.0) {
                anchors.push(anchor);
            }
        }
        for arc in &design.arcs {
            if arc.layer != layer
                || arc.net_id != zone_net
                || !arc.width.is_finite()
                || arc.width <= 0.0
            {
                continue;
            }
            let path = sample_arc(arc.start, arc.mid, arc.end, ARC_POUR_SEGMENTS);
            if let Some(anchor) = path_anchor(&path, half_diagonal + arc.width / 2.0) {
                anchors.push(anchor);
            }
        }
        anchors
    };
    // KiCad does not remove islands from a zone with no same-net electrical
    // connection, so an empty anchor set keeps every free cell.
    let anchor_mask = if anchors.is_empty() {
        None
    } else {
        Some(mark_anchor_mask(&anchors, origin_x, origin_y, columns, rows, pitch))
    };

    let edge_clearance = design
        .rules
        .min_copper_edge_clearance
        .filter(|value| value.is_finite() && *value > 0.0)
        .unwrap_or(0.0);
    let context = CellContext {
        polygons: &polygon_shapes,
        outline: outline_edges.as_ref().map(|(grid, bounds)| (grid, *bounds)),
        keepouts: &keepouts,
        obstacles: &obstacles,
        thermals: &thermals,
        half,
        half_diagonal,
        edge_clearance,
    };
    let mut free = vec![false; columns.saturating_mul(rows)];
    for row in 0..rows {
        let y = origin_y + (row as f64 + 0.5) * pitch;
        for column in 0..columns {
            let x = origin_x + (column as f64 + 0.5) * pitch;
            free[row * columns + column] = cell_is_free(&context, x, y);
        }
    }
    if let Some(anchor_mask) = anchor_mask {
        remove_islands(&mut free, &anchor_mask, columns, rows, pitch, zone.island_removal);
    }

    let mut fills = Vec::new();
    let make_fill = |start: usize, end: usize, start_row: usize, end_row: usize| ZoneFill {
        layer: Some(layer),
        points: rectangle_points(
            origin_x + start as f64 * pitch,
            origin_y + start_row as f64 * pitch,
            origin_x + end as f64 * pitch,
            origin_y + end_row as f64 * pitch,
        ),
        island: false,
    };
    // Extend each run into the next row when it has the same column span.
    let mut active: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for row in 0..rows {
        let mut runs = Vec::new();
        let mut run_start: Option<usize> = None;
        for column in 0..=columns {
            let is_free = column < columns && free[row * columns + column];
            match (run_start, is_free) {
                (None, true) => run_start = Some(column),
                (Some(start), false) => {
                    runs.push((start, column));
                    run_start = None;
                }
                _ => {}
            }
        }
        let mut next = BTreeMap::new();
        for run in runs {
            let start_row = active.remove(&run).unwrap_or(row);
            next.insert(run, start_row);
        }
        for ((start, end), start_row) in active {
            fills.push(make_fill(start, end, start_row, row));
        }
        active = next;
    }
    for ((start, end), start_row) in active {
        fills.push(make_fill(start, end, start_row, rows));
    }
    Ok(fills)
}

fn outline_active_contains(edges: &[(Point, Point)], center: &Point, corners: &[Point; 4]) -> bool {
    if !point_in_edges(edges, center) {
        return false;
    }
    corners.iter().all(|corner| point_in_edges(edges, corner))
}

fn point_in_edges(edges: &[(Point, Point)], point: &Point) -> bool {
    let mut inside = false;
    for (start, end) in edges {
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

fn rectangle_points(min_x: f64, min_y: f64, max_x: f64, max_y: f64) -> Vec<Point> {
    vec![
        Point::new(min_x, min_y),
        Point::new(max_x, min_y),
        Point::new(max_x, max_y),
        Point::new(min_x, max_y),
    ]
}

#[cfg(test)]
mod tests {
    use super::{PourConfig, PourError, fill_zones};
    use crate::{BoardZone, IslandRemoval, PcbDesign, Track, ZoneKeepout, run_drc};
    use core::{LayerKind, PcbLayer, PcbOutline, Point};
    use uuid::Uuid;

    fn board() -> PcbDesign {
        PcbDesign {
            outline: PcbOutline::rectangle(20.0, 20.0),
            layers: vec![
                PcbLayer::new(0, "F.Cu", LayerKind::Copper),
                PcbLayer::new(1, "B.Cu", LayerKind::Copper),
            ],
            ..PcbDesign::default()
        }
    }

    #[test]
    fn pour_clears_foreign_tracks_and_keeps_same_net_copper_connected() {
        let mut design = board();
        let gnd = design.create_net("GND").expect("net");
        let sig = design.create_net("SIG").expect("net");
        design.tracks.push(Track {
            id: Uuid::from_u128(1),
            net_id: sig,
            layer: 0,
            width: 0.4,
            path: vec![Point::new(2.0, 10.0), Point::new(18.0, 10.0)],
        });
        design.tracks.push(Track {
            id: Uuid::from_u128(2),
            net_id: gnd,
            layer: 0,
            width: 0.4,
            path: vec![Point::new(2.0, 15.0), Point::new(18.0, 15.0)],
        });
        design.zones.push(BoardZone {
            id: Uuid::from_u128(10),
            net_id: Some(gnd),
            layers: vec![0],
            polygons: vec![vec![
                Point::new(1.0, 1.0),
                Point::new(19.0, 1.0),
                Point::new(19.0, 19.0),
                Point::new(1.0, 19.0),
            ]],
            fills: vec![crate::ZoneFill {
                layer: Some(0),
                points: vec![Point::new(0.0, 0.0), Point::new(20.0, 0.0), Point::new(20.0, 20.0)],
                island: false,
            }],
            ..BoardZone::default()
        });

        let count = fill_zones(&mut design, PourConfig { pitch: 0.5 }).expect("pour");
        assert_eq!(count, 1);
        assert!(!design.zones[0].fills.is_empty());
        assert!(design.zones[0].fills.iter().all(|fill| fill.points.len() == 4));
        let report = run_drc(&design, &design.rules);
        assert!(
            !report.violations.iter().any(|violation| violation.rule_id == "zone-clearance"),
            "pour violated clearance: {:?}",
            report.violations
        );
        assert!(report.is_valid(), "{:?}", report.violations);
    }

    #[test]
    fn pour_keeps_copper_edge_clearance() {
        let mut design = board();
        design.rules.min_copper_edge_clearance = Some(0.5);
        let gnd = design.create_net("GND").expect("net");
        design.zones.push(BoardZone {
            id: Uuid::from_u128(30),
            net_id: Some(gnd),
            layers: vec![0],
            polygons: vec![vec![
                Point::new(0.0, 0.0),
                Point::new(20.0, 0.0),
                Point::new(20.0, 20.0),
                Point::new(0.0, 20.0),
            ]],
            ..BoardZone::default()
        });

        fill_zones(&mut design, PourConfig { pitch: 0.25 }).expect("pour");
        let fills = &design.zones[0].fills;
        assert!(!fills.is_empty());
        for fill in fills {
            for point in &fill.points {
                let edge_distance = point.x.min(20.0 - point.x).min(point.y).min(20.0 - point.y);
                assert!(
                    edge_distance >= 0.5 - 1e-9,
                    "fill point {point:?} is {edge_distance} mm from the edge"
                );
            }
        }
        let report = run_drc(&design, &design.rules);
        assert_eq!(
            report.violations.iter().filter(|v| v.rule_id == "copper-edge-clearance").count(),
            0,
            "{:?}",
            report.violations
        );
    }

    #[test]
    fn pour_respects_keepouts_and_outline_and_clears_old_fills() {
        let mut design = board();
        let gnd = design.create_net("GND").expect("net");
        design.zones.push(BoardZone {
            id: Uuid::from_u128(10),
            net_id: Some(gnd),
            layers: vec![0],
            polygons: vec![vec![
                Point::new(15.0, 15.0),
                Point::new(25.0, 15.0),
                Point::new(25.0, 25.0),
                Point::new(15.0, 25.0),
            ]],
            ..BoardZone::default()
        });
        design.zones.push(BoardZone {
            id: Uuid::from_u128(11),
            layers: vec![0],
            polygons: vec![vec![
                Point::new(1.0, 1.0),
                Point::new(4.0, 1.0),
                Point::new(4.0, 4.0),
                Point::new(1.0, 4.0),
            ]],
            keepout: Some(ZoneKeepout {
                copper_pour: true,
                tracks: false,
                vias: false,
                pads: false,
                footprints: false,
            }),
            ..BoardZone::default()
        });
        design.zones.push(BoardZone {
            id: Uuid::from_u128(12),
            net_id: None,
            layers: vec![0],
            polygons: vec![vec![Point::new(1.0, 1.0), Point::new(2.0, 1.0), Point::new(2.0, 2.0)]],
            fills: vec![crate::ZoneFill {
                layer: Some(0),
                points: vec![Point::new(0.0, 0.0), Point::new(1.0, 0.0), Point::new(0.0, 1.0)],
                island: false,
            }],
            ..BoardZone::default()
        });

        fill_zones(&mut design, PourConfig::default()).expect("pour");
        let fills = &design.zones[0].fills;
        assert!(!fills.is_empty());
        for fill in fills {
            for point in &fill.points {
                assert!(point.x <= 20.0 && point.y <= 20.0, "fill leaves outline: {point:?}");
                assert!(
                    point.x >= 4.0 - 1e-9 || point.y >= 4.0 - 1e-9,
                    "fill enters keepout: {point:?}"
                );
            }
        }
        assert!(design.zones[2].fills.is_empty(), "zone without net retained stale fills");
        assert!(design.zones[1].fills.is_empty(), "keepout has no fills");
        assert!(run_drc(&design, &design.rules).is_valid());
    }

    #[test]
    fn higher_priority_pour_clears_lower_priority_zone_on_same_layer() {
        let mut design = board();
        let gnd = design.create_net("GND").expect("net");
        let vcc = design.create_net("VCC").expect("net");
        let area = vec![
            Point::new(2.0, 2.0),
            Point::new(18.0, 2.0),
            Point::new(18.0, 18.0),
            Point::new(2.0, 18.0),
        ];
        design.zones.push(BoardZone {
            id: Uuid::from_u128(20),
            net_id: Some(gnd),
            layers: vec![0],
            polygons: vec![area.clone()],
            priority: 0,
            ..BoardZone::default()
        });
        design.zones.push(BoardZone {
            id: Uuid::from_u128(21),
            net_id: Some(vcc),
            layers: vec![0],
            polygons: vec![vec![
                Point::new(8.0, 8.0),
                Point::new(12.0, 8.0),
                Point::new(12.0, 12.0),
                Point::new(8.0, 12.0),
            ]],
            priority: 5,
            ..BoardZone::default()
        });
        fill_zones(&mut design, PourConfig { pitch: 0.5 }).expect("pour");
        assert!(!design.zones[0].fills.is_empty());
        assert!(!design.zones[1].fills.is_empty());
        for fill in &design.zones[0].fills {
            for point in &fill.points {
                let inside_high = point.x > 8.0 - 0.2
                    && point.x < 12.0 + 0.2
                    && point.y > 8.0 - 0.2
                    && point.y < 12.0 + 0.2;
                assert!(!inside_high, "low-priority fill entered high-priority area: {point:?}");
            }
        }
    }

    fn fill_covers(fills: &[crate::ZoneFill], point: Point) -> bool {
        fills.iter().any(|fill| {
            if fill.points.len() < 4 {
                return false;
            }
            let min_x = fill.points.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
            let max_x = fill.points.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
            let min_y = fill.points.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
            let max_y = fill.points.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
            point.x >= min_x && point.x <= max_x && point.y >= min_y && point.y <= max_y
        })
    }

    #[test]
    fn pour_adds_thermal_relief_around_same_net_vias() {
        let mut design = board();
        let gnd = design.create_net("GND").expect("net");
        design.vias.push(crate::Via {
            id: Uuid::from_u128(40),
            net_id: Some(gnd),
            position: Point::new(10.0, 10.0),
            layer_start: 0,
            layer_end: 1,
            diameter: 0.8,
            drill: 0.4,
        });
        design.zones.push(BoardZone {
            id: Uuid::from_u128(41),
            net_id: Some(gnd),
            layers: vec![0],
            polygons: vec![vec![
                Point::new(1.0, 1.0),
                Point::new(19.0, 1.0),
                Point::new(19.0, 19.0),
                Point::new(1.0, 19.0),
            ]],
            thermal_gap: Some(1.0),
            thermal_bridge_width: Some(0.6),
            ..BoardZone::default()
        });
        let count = fill_zones(&mut design, PourConfig { pitch: 0.25 }).expect("pour");
        assert_eq!(count, 1);
        let fills = &design.zones[0].fills;
        assert!(
            fill_covers(fills, Point::new(10.125, 10.875)),
            "vertical thermal spoke should keep copper"
        );
        assert!(
            fill_covers(fills, Point::new(10.875, 10.125)),
            "horizontal thermal spoke should keep copper"
        );
        assert!(
            !fill_covers(fills, Point::new(10.875, 10.875)),
            "diagonal gap around the via should be clear"
        );
        assert!(fill_covers(fills, Point::new(3.125, 3.125)), "far copper should remain");
        let report = run_drc(&design, &design.rules);
        assert!(report.is_valid(), "{:?}", report.violations);
    }

    #[test]
    fn pour_removes_unconnected_islands_only_when_enabled_and_anchors_exist() {
        let mut design = board();
        let gnd = design.create_net("GND").expect("gnd");
        let sig = design.create_net("SIG").expect("sig");
        design.vias.push(crate::Via {
            id: Uuid::from_u128(50),
            net_id: Some(gnd),
            position: Point::new(4.0, 4.0),
            layer_start: 0,
            layer_end: 1,
            diameter: 0.8,
            drill: 0.4,
        });
        design.tracks.push(Track {
            id: Uuid::from_u128(51),
            net_id: sig,
            layer: 0,
            width: 0.4,
            path: vec![Point::new(10.0, 1.0), Point::new(10.0, 19.0)],
        });
        design.zones.push(BoardZone {
            id: Uuid::from_u128(52),
            net_id: Some(gnd),
            layers: vec![0],
            polygons: vec![vec![
                Point::new(1.0, 1.0),
                Point::new(19.0, 1.0),
                Point::new(19.0, 19.0),
                Point::new(1.0, 19.0),
            ]],
            ..BoardZone::default()
        });
        fill_zones(&mut design, PourConfig { pitch: 0.5 }).expect("pour");
        assert!(
            fill_covers(&design.zones[0].fills, Point::new(15.25, 10.25)),
            "right side should fill when island removal is off"
        );

        design.zones[0].island_removal = IslandRemoval::Always;
        fill_zones(&mut design, PourConfig { pitch: 0.5 }).expect("pour with island removal");
        assert!(!design.zones[0].fills.is_empty());
        assert!(
            fill_covers(&design.zones[0].fills, Point::new(3.25, 10.25)),
            "region connected to the same-net via should remain"
        );
        assert!(
            !fill_covers(&design.zones[0].fills, Point::new(15.25, 10.25)),
            "region split from same-net copper should be removed"
        );

        design.zones[0].island_removal = IslandRemoval::BelowArea { area_min: 1000.0 };
        fill_zones(&mut design, PourConfig { pitch: 0.5 }).expect("small-island pour");
        assert!(!fill_covers(&design.zones[0].fills, Point::new(15.25, 10.25)));
        design.zones[0].island_removal = IslandRemoval::BelowArea { area_min: 1.0 };
        fill_zones(&mut design, PourConfig { pitch: 0.5 }).expect("large-island pour");
        assert!(fill_covers(&design.zones[0].fills, Point::new(15.25, 10.25)));
        assert!(fill_covers(&design.zones[0].fills, Point::new(3.25, 10.25)));
        let report = run_drc(&design, &design.rules);
        assert!(!report.violations.iter().any(|violation| violation.rule_id == "zone-clearance"));
    }

    #[test]
    fn pour_keeps_clear_of_foreign_arcs_and_pads_after_precompute() {
        let mut design = board();
        let gnd = design.create_net("GND").expect("gnd");
        let sig = design.create_net("SIG").expect("sig");
        design.footprints.push(crate::Footprint {
            id: Uuid::from_u128(60),
            reference_designator: "U1".into(),
            layer: "F.Cu".into(),
            pad_positions: vec![crate::PadPosition {
                number: "1".into(),
                x: 14.0,
                y: 14.0,
                width: 1.0,
                height: 1.0,
                net_id: Some(sig),
                ..crate::PadPosition::default()
            }],
            ..crate::Footprint::default()
        });
        design.arcs.push(crate::BoardArc {
            id: Uuid::from_u128(61),
            net_id: sig,
            layer: 0,
            width: 0.2,
            start: Point::new(12.0, 6.0),
            mid: Point::new(13.0, 7.0),
            end: Point::new(12.0, 8.0),
            ..crate::BoardArc::default()
        });
        design.zones.push(BoardZone {
            id: Uuid::from_u128(62),
            net_id: Some(gnd),
            layers: vec![0],
            polygons: vec![vec![
                Point::new(1.0, 1.0),
                Point::new(19.0, 1.0),
                Point::new(19.0, 19.0),
                Point::new(1.0, 19.0),
            ]],
            ..BoardZone::default()
        });
        fill_zones(&mut design, PourConfig { pitch: 0.25 }).expect("pour");
        let fills = &design.zones[0].fills;
        assert!(fill_covers(fills, Point::new(4.125, 4.125)));
        assert!(!fill_covers(fills, Point::new(14.125, 14.125)), "fill entered a foreign pad");
        assert!(
            !fill_covers(fills, Point::new(13.125, 7.125)),
            "fill entered a foreign arc clearance"
        );
        let report = run_drc(&design, &design.rules);
        assert!(
            !report.violations.iter().any(|violation| violation.rule_id == "zone-clearance"),
            "{:?}",
            report.violations
        );
    }

    #[test]
    fn pour_clips_cells_to_non_rectangular_zone_outline() {
        let mut design = board();
        let gnd = design.create_net("GND").expect("gnd");
        let polygon = vec![Point::new(1.1, 1.2), Point::new(18.7, 1.2), Point::new(10.3, 18.6)];
        design.zones.push(BoardZone {
            id: Uuid::from_u128(70),
            net_id: Some(gnd),
            layers: vec![0],
            polygons: vec![polygon.clone()],
            ..BoardZone::default()
        });
        fill_zones(&mut design, PourConfig { pitch: 0.5 }).expect("pour");
        let fills = &design.zones[0].fills;
        assert!(!fills.is_empty());
        for fill in fills {
            for point in &fill.points {
                assert!(
                    crate::board::polygon_contains(&polygon, point),
                    "fill corner {point:?} is outside the zone outline"
                );
            }
        }
        assert!(fill_covers(fills, Point::new(10.25, 5.25)));
        let report = run_drc(&design, &design.rules);
        assert!(report.is_valid(), "{:?}", report.violations);
    }

    #[test]
    fn pour_merges_vertical_runs_into_one_rectangle() {
        let mut design = board();
        let gnd = design.create_net("GND").expect("gnd");
        design.zones.push(BoardZone {
            id: Uuid::from_u128(80),
            net_id: Some(gnd),
            layers: vec![0],
            polygons: vec![vec![
                Point::new(1.0, 1.0),
                Point::new(19.0, 1.0),
                Point::new(19.0, 19.0),
                Point::new(1.0, 19.0),
            ]],
            ..BoardZone::default()
        });
        fill_zones(&mut design, PourConfig { pitch: 1.0 }).expect("pour");
        let fills = &design.zones[0].fills;
        assert_eq!(fills.len(), 1, "vertical runs should merge: {fills:?}");
        let min_x = fills[0].points.iter().map(|point| point.x).fold(f64::INFINITY, f64::min);
        let max_x = fills[0].points.iter().map(|point| point.x).fold(f64::NEG_INFINITY, f64::max);
        let min_y = fills[0].points.iter().map(|point| point.y).fold(f64::INFINITY, f64::min);
        let max_y = fills[0].points.iter().map(|point| point.y).fold(f64::NEG_INFINITY, f64::max);
        assert_eq!((min_x, min_y, max_x, max_y), (1.0, 1.0, 19.0, 19.0));
    }

    #[test]
    fn pour_keeps_zone_without_anchors_when_island_removal_is_enabled() {
        let mut design = board();
        let gnd = design.create_net("GND").expect("gnd");
        design.zones.push(BoardZone {
            id: Uuid::from_u128(90),
            net_id: Some(gnd),
            layers: vec![0],
            polygons: vec![vec![
                Point::new(2.0, 2.0),
                Point::new(18.0, 2.0),
                Point::new(18.0, 18.0),
                Point::new(2.0, 18.0),
            ]],
            island_removal: IslandRemoval::Always,
            ..BoardZone::default()
        });
        fill_zones(&mut design, PourConfig { pitch: 0.5 }).expect("pour");
        assert!(
            fill_covers(&design.zones[0].fills, Point::new(10.25, 10.25)),
            "an electrically unconnected zone keeps its fill"
        );
    }

    #[test]
    fn pour_rejects_invalid_pitch_and_oversized_zones() {
        let mut design = board();
        assert_eq!(
            fill_zones(&mut design, PourConfig { pitch: 0.0 }),
            Err(PourError::InvalidPitch)
        );
        let gnd = design.create_net("GND").expect("net");
        design.zones.push(BoardZone {
            id: Uuid::from_u128(30),
            net_id: Some(gnd),
            layers: vec![0],
            polygons: vec![vec![
                Point::new(0.0, 0.0),
                Point::new(1000.0, 0.0),
                Point::new(1000.0, 1000.0),
                Point::new(0.0, 1000.0),
            ]],
            ..BoardZone::default()
        });
        assert!(matches!(
            fill_zones(&mut design, PourConfig { pitch: 0.01 }),
            Err(PourError::TooManyCells { .. })
        ));
    }
}
