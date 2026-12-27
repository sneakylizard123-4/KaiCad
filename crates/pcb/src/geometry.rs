//! Board-space geometry predicates shared by Studio, routing and DRC helpers.
//!
//! Bounds use the board axis order `[min_x, min_y, max_x, max_y]` in
//! millimetres. Every predicate is pure and treats non-finite input as a
//! non-hit rather than panicking.

use core::Point;

use crate::board::{
    BoardGraphic, BoardGraphicKind, BoardZone, polygon_contains, polygon_distance_to_point,
};
use crate::footprint::{Footprint, OutlineShape, rotate_board_xy};
use crate::{PcbDesign, Track, Via, sample_arc};

/// Axis-aligned bounds `[min_x, min_y, max_x, max_y]` in board millimetres.
pub type Bounds = [f64; 4];

/// Axis-aligned bounds of a placed footprint.
///
/// The bounds cover the footprint outline and every pad, rotated with the
/// footprint by the shared placed-pad transform.
pub fn footprint_bounds(footprint: &Footprint) -> Bounds {
    let local = footprint_local_bounds(footprint);
    let mut bounds = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for (x, y) in
        [(local[0], local[1]), (local[2], local[1]), (local[2], local[3]), (local[0], local[3])]
    {
        let (offset_x, offset_y) = rotate_board_xy(x, y, footprint.rotation);
        let placed_x = footprint.position.x + offset_x;
        let placed_y = footprint.position.y + offset_y;
        bounds[0] = bounds[0].min(placed_x);
        bounds[1] = bounds[1].min(placed_y);
        bounds[2] = bounds[2].max(placed_x);
        bounds[3] = bounds[3].max(placed_y);
    }
    for pad in footprint.placed_pads() {
        for point in &pad.outline {
            bounds[0] = bounds[0].min(point.x);
            bounds[1] = bounds[1].min(point.y);
            bounds[2] = bounds[2].max(point.x);
            bounds[3] = bounds[3].max(point.y);
        }
    }
    bounds
}

/// Axis-aligned copper bounds of a track, including half its width.
pub fn track_bounds(track: &Track) -> Option<Bounds> {
    if track.path.is_empty() || !track.width.is_finite() || track.width < 0.0 {
        return None;
    }
    let mut bounds = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for point in &track.path {
        if !point.x.is_finite() || !point.y.is_finite() {
            return None;
        }
        bounds[0] = bounds[0].min(point.x);
        bounds[1] = bounds[1].min(point.y);
        bounds[2] = bounds[2].max(point.x);
        bounds[3] = bounds[3].max(point.y);
    }
    let half = track.width / 2.0;
    bounds[0] -= half;
    bounds[1] -= half;
    bounds[2] += half;
    bounds[3] += half;
    Some(bounds)
}

/// Axis-aligned copper bounds of a via.
pub fn via_bounds(via: &Via) -> Option<Bounds> {
    if !via.position.x.is_finite()
        || !via.position.y.is_finite()
        || !via.diameter.is_finite()
        || via.diameter <= 0.0
    {
        return None;
    }
    let half = via.diameter / 2.0;
    Some([
        via.position.x - half,
        via.position.y - half,
        via.position.x + half,
        via.position.y + half,
    ])
}

/// Whether a footprint's placement origin lies inside or on the board outline.
///
/// An outline with fewer than three points disables containment checks and
/// accepts the footprint.
pub fn footprint_inside_board(design: &PcbDesign, footprint: &Footprint) -> bool {
    if design.outline.points.len() < 3 {
        return footprint.position.x.is_finite() && footprint.position.y.is_finite();
    }
    design.outline.contains_point(&footprint.position)
}

/// Whether a point hits a placed footprint within `tolerance` millimetres.
pub fn footprint_hit(footprint: &Footprint, point: &Point, tolerance: f64) -> bool {
    let Some(local) = footprint_local_point(footprint, point) else {
        return false;
    };
    let bounds = footprint_local_bounds(footprint);
    if local.x >= bounds[0] - tolerance
        && local.x <= bounds[2] + tolerance
        && local.y >= bounds[1] - tolerance
        && local.y <= bounds[3] + tolerance
    {
        return true;
    }
    footprint.placed_pads().iter().any(|pad| {
        if !pad.width.is_finite() || !pad.height.is_finite() || !pad.rotation.is_finite() {
            return false;
        }
        let dx = point.x - pad.center.x;
        let dy = point.y - pad.center.y;
        let (local_x, local_y) = rotate_board_xy(dx, dy, -pad.rotation);
        local_x.abs() <= pad.width.max(0.0) / 2.0 + tolerance
            && local_y.abs() <= pad.height.max(0.0) / 2.0 + tolerance
    })
}

/// Whether a point hits a track within `tolerance` millimetres.
pub fn track_hit(track: &Track, point: &Point, tolerance: f64) -> bool {
    if !point.x.is_finite() || !point.y.is_finite() || !track.width.is_finite() || track.width < 0.0
    {
        return false;
    }
    let reach = track.width / 2.0 + tolerance.max(0.0);
    match track.path.as_slice() {
        [] => false,
        [only] => finite_point(only).is_some_and(|only| only.distance_to(point) <= reach),
        path => path.windows(2).any(|segment| {
            finite_point(&segment[0])
                .zip(finite_point(&segment[1]))
                .is_some_and(|(start, end)| point.distance_to_segment(&start, &end) <= reach)
        }),
    }
}

/// Whether a point hits a via within `tolerance` millimetres.
pub fn via_hit(via: &Via, point: &Point, tolerance: f64) -> bool {
    via.diameter.is_finite()
        && via.diameter > 0.0
        && via.position.x.is_finite()
        && via.position.y.is_finite()
        && via.position.distance_to(point) <= via.diameter / 2.0 + tolerance.max(0.0)
}

/// Distance from a point to a track centreline, or infinity when invalid.
pub fn point_to_track_distance(track: &Track, point: &Point) -> f64 {
    if !point.x.is_finite() || !point.y.is_finite() {
        return f64::INFINITY;
    }
    path_point_distance(&track.path, point)
}

/// Distance from a point to a via centre, or infinity when invalid.
pub fn point_to_via_distance(via: &Via, point: &Point) -> f64 {
    if !point.x.is_finite() || !point.y.is_finite() {
        return f64::INFINITY;
    }
    via.position.distance_to(point)
}

/// Distance from a point to the nearest pad centre of a footprint.
pub fn point_to_footprint_pad_distance(footprint: &Footprint, point: &Point) -> f64 {
    if !point.x.is_finite() || !point.y.is_finite() {
        return f64::INFINITY;
    }
    footprint
        .placed_pads()
        .iter()
        .map(|pad| pad.center.distance_to(point))
        .filter(|distance| distance.is_finite())
        .fold(f64::INFINITY, f64::min)
}

/// Total copper length of a track in millimetres.
pub fn track_length(track: &Track) -> f64 {
    track
        .path
        .windows(2)
        .map(|pair| pair[0].distance_to(&pair[1]))
        .filter(|length| length.is_finite())
        .sum()
}

/// Distance between two board points, or `None` when either point is invalid.
pub fn measure(start: Point, end: Point) -> Option<f64> {
    if !start.x.is_finite() || !start.y.is_finite() || !end.x.is_finite() || !end.y.is_finite() {
        return None;
    }
    let distance = start.distance_to(&end);
    distance.is_finite().then_some(distance)
}

/// Center of bounds `[min_x, min_y, max_x, max_y]`.
pub fn bounds_center(bounds: Bounds) -> Point {
    Point::new((bounds[0] + bounds[2]) / 2.0, (bounds[1] + bounds[3]) / 2.0)
}

/// Union of two non-empty bounds.
pub fn bounds_union(left: Bounds, right: Bounds) -> Bounds {
    [left[0].min(right[0]), left[1].min(right[1]), left[2].max(right[2]), left[3].max(right[3])]
}

/// Whether `bounds` lies fully inside the axis-aligned rectangle from `first`
/// to `second`, in any corner order.
pub fn bounds_inside_rect(bounds: Bounds, first: Point, second: Point) -> bool {
    if !bounds.iter().all(|value| value.is_finite())
        || !first.x.is_finite()
        || !first.y.is_finite()
        || !second.x.is_finite()
        || !second.y.is_finite()
    {
        return false;
    }
    let min_x = first.x.min(second.x);
    let min_y = first.y.min(second.y);
    let max_x = first.x.max(second.x);
    let max_y = first.y.max(second.y);
    bounds[0] >= min_x && bounds[1] >= min_y && bounds[2] <= max_x && bounds[3] <= max_y
}

/// Axis-aligned bounds of a zone outline and its fills.
///
pub fn zone_bounds(zone: &BoardZone) -> Option<Bounds> {
    let mut bounds = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    let mut any = false;
    for polygon in zone.polygons.iter().chain(zone.fills.iter().map(|fill| &fill.points)) {
        for point in polygon {
            if !point.x.is_finite() || !point.y.is_finite() {
                continue;
            }
            bounds[0] = bounds[0].min(point.x);
            bounds[1] = bounds[1].min(point.y);
            bounds[2] = bounds[2].max(point.x);
            bounds[3] = bounds[3].max(point.y);
            any = true;
        }
    }
    any.then_some(bounds)
}

/// Whether a point hits a zone outline or fill within `tolerance` millimetres.
///
/// Copper zones are also hit inside filled polygons. Keepout and rule areas are
/// selected through their polygon outline so they do not block clicks on the
/// whole area.
pub fn zone_hit(zone: &BoardZone, point: &Point, tolerance: f64) -> bool {
    if !point.x.is_finite() || !point.y.is_finite() {
        return false;
    }
    let tolerance = if tolerance.is_finite() { tolerance.max(0.0) } else { 0.0 };
    if zone
        .polygons
        .iter()
        .any(|polygon| polygon.len() >= 2 && polygon_distance_to_point(polygon, point) <= tolerance)
    {
        return true;
    }
    if zone.keepout.is_some() {
        return false;
    }
    zone.fills.iter().any(|fill| fill.points.len() >= 3 && polygon_contains(&fill.points, point))
}

/// Axis-aligned bounds of a board graphic, including half its stroke width.
///
/// Text bounds are an approximation from the stroke width and character count
/// because the graphic model does not keep font metrics.
pub fn board_graphic_bounds(graphic: &BoardGraphic) -> Option<Bounds> {
    if !graphic.width.is_finite() || graphic.width < 0.0 {
        return None;
    }
    let half = graphic.width / 2.0;
    let from_points = |points: &[Point], margin: f64| -> Option<Bounds> {
        let mut bounds = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        let mut any = false;
        for point in points {
            if !point.x.is_finite() || !point.y.is_finite() {
                return None;
            }
            bounds[0] = bounds[0].min(point.x);
            bounds[1] = bounds[1].min(point.y);
            bounds[2] = bounds[2].max(point.x);
            bounds[3] = bounds[3].max(point.y);
            any = true;
        }
        any.then(|| {
            bounds[0] -= margin;
            bounds[1] -= margin;
            bounds[2] += margin;
            bounds[3] += margin;
            bounds
        })
    };
    match &graphic.kind {
        BoardGraphicKind::Line { start, end } => from_points(&[*start, *end], half),
        BoardGraphicKind::Rectangle { start, end } => from_points(&[*start, *end], half),
        BoardGraphicKind::Circle { center, end } => {
            if !center.x.is_finite()
                || !center.y.is_finite()
                || !end.x.is_finite()
                || !end.y.is_finite()
            {
                return None;
            }
            let radius = center.distance_to(end);
            if !radius.is_finite() || radius <= 0.0 {
                return None;
            }
            let reach = radius + half;
            Some([center.x - reach, center.y - reach, center.x + reach, center.y + reach])
        }
        BoardGraphicKind::Arc { start, mid, end } => {
            if !start.x.is_finite()
                || !start.y.is_finite()
                || !mid.x.is_finite()
                || !mid.y.is_finite()
                || !end.x.is_finite()
                || !end.y.is_finite()
            {
                return None;
            }
            let points = sample_arc(*start, *mid, *end, 16);
            from_points(&points, half)
        }
        BoardGraphicKind::Polygon { points } => {
            if points.is_empty() {
                return None;
            }
            from_points(points, half)
        }
        BoardGraphicKind::Text { text, position, .. } => {
            if !position.x.is_finite() || !position.y.is_finite() {
                return None;
            }
            let height = graphic.width.max(0.5);
            let width = height * 0.6 * text.chars().count().max(1) as f64;
            Some([
                position.x - width / 2.0,
                position.y - height / 2.0,
                position.x + width / 2.0,
                position.y + height / 2.0,
            ])
        }
    }
}

/// Whether a point hits a board graphic within `tolerance` millimetres.
///
pub fn board_graphic_hit(graphic: &BoardGraphic, point: &Point, tolerance: f64) -> bool {
    if !point.x.is_finite()
        || !point.y.is_finite()
        || !graphic.width.is_finite()
        || graphic.width < 0.0
    {
        return false;
    }
    let tolerance = if tolerance.is_finite() { tolerance.max(0.0) } else { 0.0 };
    let reach = graphic.width / 2.0 + tolerance;
    let path_hit = |path: &[Point]| -> bool {
        match path {
            [] => false,
            [single] => {
                finite_point(single).is_some_and(|single| single.distance_to(point) <= reach)
            }
            _ => path.windows(2).any(|segment| {
                finite_point(&segment[0])
                    .zip(finite_point(&segment[1]))
                    .is_some_and(|(start, end)| point.distance_to_segment(&start, &end) <= reach)
            }),
        }
    };
    match &graphic.kind {
        BoardGraphicKind::Line { start, end } => path_hit(&[*start, *end]),
        BoardGraphicKind::Rectangle { start, end } => {
            if !start.x.is_finite()
                || !start.y.is_finite()
                || !end.x.is_finite()
                || !end.y.is_finite()
            {
                return false;
            }
            let corners =
                [*start, Point::new(end.x, start.y), *end, Point::new(start.x, end.y), *start];
            if path_hit(&corners) {
                return true;
            }
            graphic.is_filled()
                && point.x >= start.x.min(end.x)
                && point.x <= start.x.max(end.x)
                && point.y >= start.y.min(end.y)
                && point.y <= start.y.max(end.y)
        }
        BoardGraphicKind::Circle { center, end } => {
            if !center.x.is_finite()
                || !center.y.is_finite()
                || !end.x.is_finite()
                || !end.y.is_finite()
            {
                return false;
            }
            let radius = center.distance_to(end);
            if !radius.is_finite() || radius <= 0.0 {
                return false;
            }
            let distance = center.distance_to(point);
            (distance - radius).abs() <= reach || (graphic.is_filled() && distance <= radius)
        }
        BoardGraphicKind::Arc { start, mid, end } => {
            if !start.x.is_finite()
                || !start.y.is_finite()
                || !mid.x.is_finite()
                || !mid.y.is_finite()
                || !end.x.is_finite()
                || !end.y.is_finite()
            {
                return false;
            }
            path_hit(&sample_arc(*start, *mid, *end, 24))
        }
        BoardGraphicKind::Polygon { points } => {
            if points.len() < 2 {
                return false;
            }
            if path_hit(points)
                || (points.len() >= 3
                    && (points.first().zip(points.last()).is_some_and(|(first, last)| {
                        point.distance_to_segment(last, first) <= reach
                    })))
            {
                return true;
            }
            graphic.is_filled() && polygon_contains(points, point)
        }
        BoardGraphicKind::Text { .. } => board_graphic_bounds(graphic).is_some_and(|bounds| {
            point.x >= bounds[0] - tolerance
                && point.x <= bounds[2] + tolerance
                && point.y >= bounds[1] - tolerance
                && point.y <= bounds[3] + tolerance
        }),
    }
}

/// Validate that `points` form one simple, closed, finite board outline.
///
/// The last point connects back to the first. Repeated points, zero area and
/// crossing edges are rejected. Returns a short reason when invalid.
pub fn validate_outline_points(points: &[Point]) -> Result<(), &'static str> {
    if points.len() < 3 {
        return Err("outline needs at least three points");
    }
    if points.iter().any(|point| !point.x.is_finite() || !point.y.is_finite()) {
        return Err("outline points must be finite");
    }
    let count = points.len();
    for index in 0..count {
        let next = (index + 1) % count;
        if points[index].distance_to(&points[next]) <= 1e-9 {
            return Err("outline points must not repeat");
        }
    }
    let mut area = 0.0;
    for index in 0..count {
        let next = (index + 1) % count;
        area += points[index].x * points[next].y - points[next].x * points[index].y;
    }
    if area.abs() <= 1e-9 {
        return Err("outline must enclose an area");
    }
    for first in 0..count {
        let first_start = &points[first];
        let first_end = &points[(first + 1) % count];
        for second in first + 2..count {
            if first == 0 && second == count - 1 {
                continue;
            }
            let second_start = &points[second];
            let second_end = &points[(second + 1) % count];
            if segments_intersect(first_start, first_end, second_start, second_end) {
                return Err("outline must not cross itself");
            }
        }
    }
    Ok(())
}

fn segments_intersect(a: &Point, b: &Point, c: &Point, d: &Point) -> bool {
    let cross = |start: &Point, end: &Point, point: &Point| -> f64 {
        (end.x - start.x) * (point.y - start.y) - (end.y - start.y) * (point.x - start.x)
    };
    let o1 = cross(a, b, c);
    let o2 = cross(a, b, d);
    let o3 = cross(c, d, a);
    let o4 = cross(c, d, b);
    let epsilon = 1e-9;
    if ((o1 > epsilon && o2 < -epsilon) || (o1 < -epsilon && o2 > epsilon))
        && ((o3 > epsilon && o4 < -epsilon) || (o3 < -epsilon && o4 > epsilon))
    {
        return true;
    }
    let on_segment = |start: &Point, end: &Point, point: &Point| -> bool {
        point.distance_to_segment(start, end) <= epsilon
    };
    on_segment(a, b, c) || on_segment(a, b, d) || on_segment(c, d, a) || on_segment(c, d, b)
}

fn footprint_local_point(footprint: &Footprint, point: &Point) -> Option<Point> {
    if !point.x.is_finite()
        || !point.y.is_finite()
        || !footprint.rotation.is_finite()
        || !footprint.position.x.is_finite()
        || !footprint.position.y.is_finite()
    {
        return None;
    }
    let dx = point.x - footprint.position.x;
    let dy = point.y - footprint.position.y;
    let (x, y) = rotate_board_xy(dx, dy, -footprint.rotation);
    Some(Point::new(x, y))
}

fn footprint_local_bounds(footprint: &Footprint) -> Bounds {
    let (x, y, width, height) = match footprint.outline.shape {
        OutlineShape::Rectangle { x, y, width, height }
        | OutlineShape::RoundedRectangle { x, y, width, height, .. } => (x, y, width, height),
    };
    let mut bounds = [x, y, x + width, y + height];
    for pad in &footprint.pad_positions {
        let half = pad.width.abs().max(pad.height.abs()) / 2.0;
        bounds[0] = bounds[0].min(pad.x - half);
        bounds[1] = bounds[1].min(pad.y - half);
        bounds[2] = bounds[2].max(pad.x + half);
        bounds[3] = bounds[3].max(pad.y + half);
    }
    bounds
}

fn path_point_distance(path: &[Point], point: &Point) -> f64 {
    match path {
        [] => f64::INFINITY,
        [single] => single.distance_to(point),
        _ => path
            .windows(2)
            .map(|window| point.distance_to_segment(&window[0], &window[1]))
            .fold(f64::INFINITY, f64::min),
    }
}

fn finite_point(point: &Point) -> Option<Point> {
    (point.x.is_finite() && point.y.is_finite()).then_some(*point)
}

#[cfg(test)]
mod tests {
    use super::{
        bounds_inside_rect, footprint_bounds, footprint_hit, measure, track_bounds, track_hit,
        track_length, via_bounds, via_hit,
    };
    use crate::footprint::{Footprint, PadPosition, PadType};
    use crate::{Track, Via};
    use core::Point;

    fn footprint() -> Footprint {
        Footprint {
            name: "R_0603".into(),
            reference_designator: "R1".into(),
            position: Point::new(10.0, 10.0),
            rotation: 90.0,
            pad_positions: vec![PadPosition {
                number: "1".into(),
                x: -0.8,
                y: 0.0,
                pad_type: PadType::SurfaceMount,
                width: 1.4,
                height: 0.8,
                ..PadPosition::default()
            }],
            ..Footprint::default()
        }
    }

    #[test]
    fn bounds_cover_rotated_footprints_tracks_and_vias() {
        let bounds = footprint_bounds(&footprint());
        assert!(bounds[0] <= 9.3 && bounds[2] >= 11.0, "{bounds:?}");
        assert!(bounds[1] <= 9.0 && bounds[3] >= 11.5, "{bounds:?}");

        let track = Track {
            width: 0.5,
            path: vec![Point::new(1.0, 2.0), Point::new(4.0, 6.0)],
            ..Track::default()
        };
        let bounds = track_bounds(&track).expect("track bounds");
        assert_eq!(bounds, [0.75, 1.75, 4.25, 6.25]);
        assert!((track_length(&track) - 5.0).abs() < 1e-9);

        let via = Via { position: Point::new(3.0, 4.0), diameter: 0.6, ..Via::default() };
        assert_eq!(via_bounds(&via), Some([2.7, 3.7, 3.3, 4.3]));
    }

    #[test]
    fn hit_tests_and_measurement_use_board_geometry() {
        let footprint = footprint();
        assert!(footprint_hit(&footprint, &Point::new(10.8, 10.0), 0.05));
        assert!(!footprint_hit(&footprint, &Point::new(20.0, 20.0), 0.05));

        let track = Track {
            width: 0.4,
            path: vec![Point::new(0.0, 0.0), Point::new(5.0, 0.0)],
            ..Track::default()
        };
        assert!(track_hit(&track, &Point::new(2.5, 0.15), 0.05));
        assert!(!track_hit(&track, &Point::new(2.5, 0.5), 0.05));

        let via = Via { position: Point::new(1.0, 2.0), diameter: 0.6, ..Via::default() };
        assert!(via_hit(&via, &Point::new(1.2, 2.0), 0.0));
        assert!(!via_hit(&via, &Point::new(2.0, 2.0), 0.0));

        assert_eq!(measure(Point::new(0.0, 0.0), Point::new(3.0, 4.0)), Some(5.0));
        assert_eq!(measure(Point::new(f64::NAN, 0.0), Point::new(1.0, 1.0)), None);
        assert!(bounds_inside_rect(
            [1.0, 1.0, 2.0, 2.0],
            Point::new(0.0, 0.0),
            Point::new(3.0, 3.0)
        ));
        assert!(!bounds_inside_rect(
            [1.0, 1.0, 2.0, 2.0],
            Point::new(0.0, 0.0),
            Point::new(1.5, 3.0)
        ));
    }
}
