//! Deterministic 2D and 3D rasterization of PCB designs.

use pcb::PcbDesign;

use crate::framebuffer::pixel_count;
use crate::stroke_font;
use crate::{Camera, Color, Framebuffer, RendererError, ViewMode};

const BOARD_THICKNESS: f64 = 1.6;

// KiCad 10 "KiCad Default" PCB colours, taken from the `board` section of
// ~/.config/kicad/10.0/colors/user.json. The canvas and the unfilled board
// area are both the near-black PCB background, as in KiCad's 2D board view.
const BACKGROUND: Color = Color::rgb(0, 16, 35);
const BOARD_FILL: Color = BACKGROUND;
const BOARD_EDGE: Color = Color::rgb(208, 210, 205);
const COPPER_TOP: Color = Color::rgb(200, 52, 52);
const COPPER_BOTTOM: Color = Color::rgb(77, 127, 196);
/// KiCad's `copper.in1` through `copper.in9` colours.
const COPPER_INNER: [Color; 9] = [
    Color::rgb(127, 200, 127),
    Color::rgb(206, 125, 44),
    Color::rgb(79, 203, 203),
    Color::rgb(219, 98, 139),
    Color::rgb(167, 165, 198),
    Color::rgb(40, 204, 217),
    Color::rgb(232, 178, 167),
    Color::rgb(242, 237, 161),
    Color::rgb(141, 203, 129),
];
/// KiCad's looping palette for copper layers beyond `In9.Cu`.
const COPPER_LOOP: [Color; 7] = [
    Color::rgb(237, 124, 51),
    Color::rgb(91, 195, 235),
    Color::rgb(247, 111, 142),
    Color::rgb(167, 165, 198),
    Color::rgb(40, 204, 217),
    Color::rgb(232, 178, 167),
    Color::rgb(242, 237, 161),
];
/// Gold used by 3D pads and via barrels.
const PAD_COPPER: Color = Color::rgb(194, 194, 0);
const GRAPHIC_COLOR: Color = Color::rgb(194, 194, 194);
const F_SILK_COLOR: Color = Color::rgb(242, 237, 161);
const B_SILK_COLOR: Color = Color::rgb(232, 178, 167);
const F_FAB_COLOR: Color = Color::rgb(175, 175, 175);
const B_FAB_COLOR: Color = Color::rgb(88, 93, 132);
const F_COURTYARD_COLOR: Color = Color::rgb(255, 38, 226);
const B_COURTYARD_COLOR: Color = Color::rgb(38, 233, 255);
const KEEPOUT_COLOR: Color = Color::rgb(255, 196, 64);
/// `via_hole` and `via_holewalls`.
const VIA_HOLE: Color = Color::rgb(227, 183, 46);
const VIA_HOLE_WALL: Color = Color::rgb(236, 236, 236);
/// KiCad draws plated pad holes in the board background colour.
const PAD_HOLE: Color = BACKGROUND;
const NON_PLATED_HOLE: Color = Color::rgb(26, 196, 210);
const DRILL: Color = BACKGROUND;
/// Default plated-hole wall thickness in millimetres.
const HOLE_WALL: f64 = 0.035;

#[derive(Debug, Clone, Copy)]
struct Bounds {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

#[derive(Debug, Clone)]
struct PadShape {
    corners: [(f64, f64); 4],
    center: (f64, f64),
    drill: Option<f64>,
    non_plated: bool,
    copper_layer: PadCopperLayer,
}

/// Which copper layers a pad occupies, for the layer-visibility filter.
#[derive(Debug, Clone, Copy)]
enum PadCopperLayer {
    /// Surface-mount pad on one copper layer id.
    Layer(u16),
    /// Through-hole pad on every copper layer.
    AllCopper,
    /// Footprint side is unknown, so the pad stays visible.
    Always,
}

pub(crate) fn render_pcb(
    design: &PcbDesign,
    framebuffer: &mut Framebuffer,
    depth: &mut [f64],
    view: ViewMode,
    camera: &Camera,
    board_view: crate::BoardView,
) -> Result<(), RendererError> {
    match view {
        ViewMode::TwoD => render_2d(design, framebuffer, &board_view),
        ViewMode::ThreeD => render_3d(design, framebuffer, depth, camera, &board_view),
    }
}

fn render_2d(
    design: &PcbDesign,
    framebuffer: &mut Framebuffer,
    board_view: &crate::BoardView,
) -> Result<(), RendererError> {
    framebuffer.clear(BACKGROUND);
    let transform = crate::BoardTransform::for_view(
        design,
        framebuffer.width(),
        framebuffer.height(),
        board_view.clone(),
    )?;
    let scale = transform.scale();
    let map = |point: (f64, f64)| {
        let [x, y] = transform.board_to_pixel(point.0, point.1);
        (x, y)
    };

    // The unfilled board is the same colour as the canvas background, so the
    // cleared framebuffer already has the fill and only the edge is stroked.
    let outline: Vec<(f64, f64)> =
        design.outline.points.iter().map(|point| map((point.x, point.y))).collect();

    let copper = copper_layers(design);
    let mut mapped: Vec<(f64, f64)> = Vec::new();
    for layer in copper.iter().rev() {
        let colour = copper_colour(&copper, *layer);
        if layer_visible(&board_view.visible_layers, *layer) {
            for zone in design.zones.iter().filter(|zone| !zone.is_keepout()) {
                for fill in zone.filled_polygons(*layer) {
                    mapped.clear();
                    mapped.extend(fill.iter().map(|point| map((point.x, point.y))));
                    fill_polygon(framebuffer, &mapped, colour);
                }
            }
        }
        for track in design.tracks.iter().filter(|track| {
            track.layer == *layer && layer_visible(&board_view.visible_layers, track.layer)
        }) {
            if !track.width.is_finite() || track.width <= 0.0 {
                continue;
            }
            let line_width = (track.width * scale).max(1.0);
            for segment in track.path.windows(2) {
                draw_thick_line(
                    framebuffer,
                    map((segment[0].x, segment[0].y)),
                    map((segment[1].x, segment[1].y)),
                    line_width,
                    colour,
                );
            }
        }
        for arc in design.arcs.iter().filter(|arc| {
            arc.layer == *layer && layer_visible(&board_view.visible_layers, arc.layer)
        }) {
            if !arc.width.is_finite() || arc.width <= 0.0 {
                continue;
            }
            let line_width = (arc.width * scale).max(1.0);
            let points = pcb::sample_arc(arc.start, arc.mid, arc.end, 64);
            for segment in points.windows(2) {
                draw_thick_line(
                    framebuffer,
                    map((segment[0].x, segment[0].y)),
                    map((segment[1].x, segment[1].y)),
                    line_width,
                    colour,
                );
            }
        }
    }

    // Pads use their copper layer colour, as in KiCad. Through-hole pads use
    // the front-most visible copper layer and their hole is punched out.
    for pad in pad_shapes(design) {
        let Some(colour) = pad_colour(&pad, &board_view.visible_layers, &copper) else {
            continue;
        };
        let corners: Vec<(f64, f64)> = pad.corners.iter().copied().map(map).collect();
        fill_polygon(framebuffer, &corners, colour);
        if let Some(drill) = pad.drill.filter(|drill| drill.is_finite() && *drill > 0.0) {
            let (x, y) = map(pad.center);
            let hole = if pad.non_plated { NON_PLATED_HOLE } else { PAD_HOLE };
            fill_circle(framebuffer, x, y, drill * scale / 2.0, hole);
        }
    }

    for via in &design.vias {
        let Some(colour) = via_colour(via, &board_view.visible_layers, &copper) else {
            continue;
        };
        if !via.position.x.is_finite()
            || !via.position.y.is_finite()
            || !via.diameter.is_finite()
            || via.diameter <= 0.0
        {
            continue;
        }
        let (x, y) = map((via.position.x, via.position.y));
        fill_circle(framebuffer, x, y, via.diameter * scale / 2.0, colour);
        if via.drill.is_finite() && via.drill > 0.0 {
            let hole = via.drill * scale / 2.0;
            fill_circle(framebuffer, x, y, hole + HOLE_WALL * scale, VIA_HOLE_WALL);
            fill_circle(framebuffer, x, y, hole, VIA_HOLE);
        }
    }

    for zone in &design.zones {
        if !zone.layers.is_empty()
            && zone.layers.iter().all(|layer| !layer_visible(&board_view.visible_layers, *layer))
        {
            continue;
        }
        let keepout = zone.is_keepout();
        let colour = if keepout {
            KEEPOUT_COLOR
        } else {
            zone.layers.first().map(|layer| copper_colour(&copper, *layer)).unwrap_or(BOARD_EDGE)
        };
        for polygon in &zone.polygons {
            if polygon.len() < 2 {
                continue;
            }
            mapped.clear();
            mapped.extend(polygon.iter().map(|point| map((point.x, point.y))));
            for index in 0..mapped.len() {
                draw_thick_line(
                    framebuffer,
                    mapped[index],
                    mapped[(index + 1) % mapped.len()],
                    1.0,
                    colour,
                );
            }
        }
    }
    for graphic in &design.graphics {
        if !layer_visible(&board_view.visible_layers, graphic.layer) {
            continue;
        }
        let colour = graphic_colour(design, &copper, graphic.layer);
        if matches!(graphic.kind, pcb::BoardGraphicKind::Text { .. })
            && !graphic.text_polygons.is_empty()
        {
            for polygon in &graphic.text_polygons {
                if polygon.len() < 3 {
                    continue;
                }
                mapped.clear();
                mapped.extend(polygon.iter().map(|point| map((point.x, point.y))));
                fill_polygon(framebuffer, &mapped, colour);
            }
            continue;
        }
        let line_width = (graphic.width.abs() * scale).max(1.0);
        draw_board_graphic_2d(framebuffer, graphic, &map, colour, line_width, scale);
    }

    // Footprint graphics and text are stored in footprint-local coordinates.
    for footprint in &design.footprints {
        if !footprint.position.x.is_finite()
            || !footprint.position.y.is_finite()
            || !footprint.rotation.is_finite()
        {
            continue;
        }
        let footprint_map = |point: (f64, f64)| {
            let (x, y) = pcb::rotate_board_xy(point.0, point.1, footprint.rotation);
            map((footprint.position.x + x, footprint.position.y + y))
        };
        for graphic in &footprint.graphics {
            if !layer_visible(&board_view.visible_layers, graphic.layer) {
                continue;
            }
            let colour = graphic_colour(design, &copper, graphic.layer);
            if matches!(graphic.kind, pcb::BoardGraphicKind::Text { .. })
                && !graphic.text_polygons.is_empty()
            {
                for polygon in &graphic.text_polygons {
                    if polygon.len() < 3 {
                        continue;
                    }
                    mapped.clear();
                    mapped.extend(polygon.iter().map(|point| footprint_map((point.x, point.y))));
                    fill_polygon(framebuffer, &mapped, colour);
                }
                continue;
            }
            let line_width = (graphic.width.abs() * scale).max(1.0);
            draw_board_graphic_2d(framebuffer, graphic, &footprint_map, colour, line_width, scale);
        }
        for (text, placement) in [
            (footprint.reference_designator.as_str(), footprint.reference_text.as_ref()),
            (footprint.value.as_str(), footprint.value_text.as_ref()),
        ] {
            let Some(placement) = placement else {
                continue;
            };
            if placement.hidden
                || text.is_empty()
                || !layer_visible(&board_view.visible_layers, placement.layer)
                || !placement.position.x.is_finite()
                || !placement.position.y.is_finite()
                || !placement.rotation.is_finite()
                || !placement.size.is_finite()
                || placement.size <= 0.0
            {
                continue;
            }
            let (dx, dy) = pcb::rotate_board_xy(
                placement.position.x,
                placement.position.y,
                footprint.rotation,
            );
            let colour = graphic_colour(design, &copper, placement.layer);
            if !placement.text_polygons.is_empty() {
                for polygon in &placement.text_polygons {
                    if polygon.len() < 3 {
                        continue;
                    }
                    mapped.clear();
                    mapped.extend(polygon.iter().map(|point| footprint_map((point.x, point.y))));
                    fill_polygon(framebuffer, &mapped, colour);
                }
                continue;
            }
            draw_text_2d(
                framebuffer,
                text,
                (footprint.position.x + dx, footprint.position.y + dy),
                footprint.rotation + placement.rotation,
                placement.size,
                placement.thickness,
                scale,
                &map,
                colour,
            );
        }
    }

    let edge_visible = design
        .layers
        .iter()
        .find(|layer| layer.name == "Edge.Cuts")
        .is_none_or(|layer| layer_visible(&board_view.visible_layers, layer.id));
    if edge_visible {
        let outline_width = (scale * 0.15).clamp(1.0, 4.0);
        for index in 0..outline.len() {
            draw_thick_line(
                framebuffer,
                outline[index],
                outline[(index + 1) % outline.len()],
                outline_width,
                BOARD_EDGE,
            );
        }
    }

    Ok(())
}

fn draw_board_graphic_2d(
    framebuffer: &mut Framebuffer,
    graphic: &pcb::BoardGraphic,
    map: &impl Fn((f64, f64)) -> (f64, f64),
    colour: Color,
    line_width: f64,
    scale: f64,
) {
    use pcb::BoardGraphicKind;
    let closed = |framebuffer: &mut Framebuffer, points: &[(f64, f64)]| {
        if points.len() < 2 {
            return;
        }
        for index in 0..points.len() {
            draw_thick_line(
                framebuffer,
                points[index],
                points[(index + 1) % points.len()],
                line_width,
                colour,
            );
        }
    };
    match &graphic.kind {
        BoardGraphicKind::Line { start, end } => draw_thick_line(
            framebuffer,
            map((start.x, start.y)),
            map((end.x, end.y)),
            line_width,
            colour,
        ),
        BoardGraphicKind::Rectangle { start, end } => {
            let corners = [
                map((start.x, start.y)),
                map((end.x, start.y)),
                map((end.x, end.y)),
                map((start.x, end.y)),
            ];
            if graphic.is_filled() {
                fill_polygon(framebuffer, &corners, colour);
            }
            closed(framebuffer, &corners);
        }
        BoardGraphicKind::Circle { center, end } => {
            let radius = center.distance_to(end);
            if !radius.is_finite() || radius <= 0.0 {
                return;
            }
            let points: Vec<(f64, f64)> = (0..=48)
                .map(|index| {
                    let angle = std::f64::consts::TAU * index as f64 / 48.0;
                    map((center.x + angle.cos() * radius, center.y + angle.sin() * radius))
                })
                .collect();
            if graphic.is_filled() {
                fill_polygon(framebuffer, &points, colour);
            }
            closed(framebuffer, &points[..points.len().saturating_sub(1)]);
        }
        BoardGraphicKind::Arc { start, mid, end } => {
            let points = pcb::sample_arc(*start, *mid, *end, 32);
            for window in points.windows(2) {
                draw_thick_line(
                    framebuffer,
                    map((window[0].x, window[0].y)),
                    map((window[1].x, window[1].y)),
                    line_width,
                    colour,
                );
            }
        }
        BoardGraphicKind::Polygon { points } => {
            let mapped: Vec<(f64, f64)> =
                points.iter().map(|point| map((point.x, point.y))).collect();
            if graphic.is_filled() {
                fill_polygon(framebuffer, &mapped, colour);
            }
            closed(framebuffer, &mapped);
        }
        BoardGraphicKind::Text { text, position, rotation } => {
            draw_text_2d(
                framebuffer,
                text,
                (position.x, position.y),
                *rotation,
                graphic.text_size,
                graphic.width,
                scale,
                map,
                colour,
            );
        }
    }
}

fn graphic_colour(design: &PcbDesign, copper: &[u16], layer: u16) -> Color {
    if let Some(entry) = design.layers.iter().find(|candidate| candidate.id == layer) {
        if entry.is_copper() {
            return copper_colour(copper, layer);
        }
        match entry.name.as_str() {
            "F.SilkS" | "F.Silkscreen" | "F.Silk" => return F_SILK_COLOR,
            "B.SilkS" | "B.Silkscreen" | "B.Silk" => return B_SILK_COLOR,
            "F.Fab" => return F_FAB_COLOR,
            "B.Fab" => return B_FAB_COLOR,
            "F.CrtYd" | "F.Courtyard" => return F_COURTYARD_COLOR,
            "B.CrtYd" | "B.Courtyard" => return B_COURTYARD_COLOR,
            "Edge.Cuts" => return BOARD_EDGE,
            "Margin" => return F_COURTYARD_COLOR,
            "F.Adhes" => return Color::rgb(132, 0, 132),
            "B.Adhes" => return Color::rgb(0, 0, 132),
            "F.Mask" => return Color::rgb(86, 50, 123),
            "B.Mask" => return Color::rgb(1, 112, 116),
            "F.Paste" => return Color::rgb(162, 146, 142),
            "B.Paste" => return Color::rgb(0, 176, 178),
            "Dwgs.User" => return Color::rgb(194, 194, 194),
            "Cmts.User" => return Color::rgb(89, 148, 220),
            "Eco1.User" => return Color::rgb(180, 219, 210),
            "Eco2.User" => return Color::rgb(216, 200, 82),
            name if name.starts_with("User.") => {
                const USER: [Color; 4] = [
                    Color::rgb(194, 194, 194),
                    Color::rgb(89, 148, 220),
                    Color::rgb(180, 219, 210),
                    Color::rgb(216, 200, 82),
                ];
                let index = name[5..].parse::<usize>().unwrap_or(1).saturating_sub(1);
                return USER[index % USER.len()];
            }
            _ => {}
        }
    }
    GRAPHIC_COLOR
}

/// Draw text with KiCad's stroke font in board space.
#[allow(clippy::too_many_arguments)]
fn draw_text_2d(
    framebuffer: &mut Framebuffer,
    text: &str,
    position: (f64, f64),
    rotation_degrees: f64,
    size: f64,
    thickness: f64,
    scale: f64,
    map: &impl Fn((f64, f64)) -> (f64, f64),
    colour: Color,
) {
    if text.is_empty()
        || !size.is_finite()
        || size <= 0.0
        || !rotation_degrees.is_finite()
        || !position.0.is_finite()
        || !position.1.is_finite()
    {
        return;
    }
    let thickness = if thickness.is_finite() && thickness > 0.0 { thickness } else { size / 8.0 };
    let line_width = (thickness * scale).max(1.0);
    let lines: Vec<&str> = text.split('\n').collect();
    let line_height = size * 1.3;
    let total_height = line_height * lines.len() as f64;
    for (line_index, line) in lines.iter().enumerate() {
        let line_width_mm: f64 = line.chars().map(|c| stroke_font::glyph(c).width * size).sum();
        let mut pen_x = position.0 - line_width_mm / 2.0;
        let line_center = position.1 - total_height / 2.0 + line_height * (line_index as f64 + 0.5);
        let baseline = line_center + size * 0.425;
        for character in line.chars() {
            let glyph = stroke_font::glyph(character);
            for stroke in &glyph.strokes {
                for pair in stroke.windows(2) {
                    let map_point = |(gx, gy): (f64, f64)| {
                        let local_x = pen_x + gx * size;
                        let local_y = baseline + gy * size;
                        let (rx, ry) = pcb::rotate_board_xy(
                            local_x - position.0,
                            local_y - position.1,
                            rotation_degrees,
                        );
                        map((position.0 + rx, position.1 + ry))
                    };
                    draw_thick_line(
                        framebuffer,
                        map_point(pair[0]),
                        map_point(pair[1]),
                        line_width,
                        colour,
                    );
                }
            }
            pen_x += glyph.width * size;
        }
    }
}

fn render_3d(
    design: &PcbDesign,
    framebuffer: &mut Framebuffer,
    depth: &mut [f64],
    camera: &Camera,
    board_view: &crate::BoardView,
) -> Result<(), RendererError> {
    let pixel_count = pixel_count(framebuffer.width(), framebuffer.height())
        .ok_or_else(|| RendererError::InvalidConfig("framebuffer has no pixels".to_string()))?;
    if depth.len() != pixel_count {
        return Err(RendererError::InvalidConfig(
            "depth buffer does not match the framebuffer".to_string(),
        ));
    }
    framebuffer.clear(BACKGROUND);
    depth.fill(f64::INFINITY);

    board_bounds(design)?;
    let projector = Projector::new(camera, framebuffer.width(), framebuffer.height())?;
    let copper = copper_layers(design);
    let mut faces = Vec::new();
    add_board(&mut faces, design);
    for track in &design.tracks {
        if !layer_visible(&board_view.visible_layers, track.layer) {
            continue;
        }
        if !track.width.is_finite() || track.width <= 0.0 {
            continue;
        }
        let colour = copper_colour(&copper, track.layer);
        for segment in track.path.windows(2) {
            if let Some(quad) = segment_quad(
                (segment[0].x, segment[0].y),
                (segment[1].x, segment[1].y),
                track.width,
                BOARD_THICKNESS + 0.02,
            ) {
                add_quad(&mut faces, quad, colour);
            }
        }
    }
    for arc in &design.arcs {
        if !layer_visible(&board_view.visible_layers, arc.layer) {
            continue;
        }
        if !arc.width.is_finite() || arc.width <= 0.0 {
            continue;
        }
        let colour = copper_colour(&copper, arc.layer);
        let points = pcb::sample_arc(arc.start, arc.mid, arc.end, 48);
        for segment in points.windows(2) {
            if let Some(quad) = segment_quad(
                (segment[0].x, segment[0].y),
                (segment[1].x, segment[1].y),
                arc.width,
                BOARD_THICKNESS + 0.02,
            ) {
                add_quad(&mut faces, quad, colour);
            }
        }
    }
    for pad in pad_shapes(design) {
        if !pad_visible(&pad, &board_view.visible_layers, &copper) {
            continue;
        }
        let quad = pad.corners.map(|(x, y)| [x, y, BOARD_THICKNESS + 0.04]);
        add_quad(&mut faces, quad, PAD_COPPER);
    }
    for via in &design.vias {
        if !via_visible(via, &board_view.visible_layers, &copper) {
            continue;
        }
        if !via.position.x.is_finite()
            || !via.position.y.is_finite()
            || !via.diameter.is_finite()
            || via.diameter <= 0.0
        {
            continue;
        }
        add_prism(
            &mut faces,
            (via.position.x, via.position.y),
            via.diameter / 2.0,
            0.0,
            BOARD_THICKNESS + 0.06,
            VIA_HOLE,
        );
        if via.drill.is_finite() && via.drill > 0.0 {
            add_disc(
                &mut faces,
                (via.position.x, via.position.y),
                via.drill / 2.0,
                BOARD_THICKNESS + 0.08,
                DRILL,
            );
        }
    }

    // Draw the flat top surfaces (board and copper pours) with scanline fills
    // and exact plane depth. This avoids triangulating large zone-fill
    // polygons and keeps depth consistent with the small copper faces.
    let outline_points: Vec<(f64, f64)> =
        design.outline.points.iter().map(|point| (point.x, point.y)).collect();
    rasterize_flat_polygon(
        framebuffer,
        depth,
        &projector,
        &outline_points,
        BOARD_THICKNESS,
        BOARD_FILL.shade(TOP_BRIGHTNESS),
    );
    for zone in design.zones.iter().filter(|zone| !zone.is_keepout()) {
        for layer in &zone.layers {
            if !layer_visible(&board_view.visible_layers, *layer) {
                continue;
            }
            let colour = copper_colour(&copper, *layer).shade(0.8).shade(TOP_BRIGHTNESS);
            for fill in zone.filled_polygons(*layer) {
                if fill.len() < 3 {
                    continue;
                }
                let points: Vec<(f64, f64)> = fill.iter().map(|point| (point.x, point.y)).collect();
                rasterize_flat_polygon(
                    framebuffer,
                    depth,
                    &projector,
                    &points,
                    BOARD_THICKNESS + 0.012,
                    colour,
                );
            }
        }
    }

    for face in &faces {
        // Board files are Y-down. Mirror Y into the right-handed 3D world so
        // the perspective view has the same top/bottom orientation as 2D.
        let vertices = face.vertices.map(|[x, y, z]| [x, -y, z]);
        let Some(vertices) = projector.project(vertices) else {
            continue;
        };
        rasterize(framebuffer, depth, vertices, face.colour);
    }
    Ok(())
}

fn board_bounds(design: &PcbDesign) -> Result<Bounds, RendererError> {
    let bbox = design
        .outline
        .bounding_box()
        .ok_or_else(|| RendererError::InvalidConfig("board outline is empty".to_string()))?;
    let bounds =
        Bounds { min_x: bbox.min.x, min_y: bbox.min.y, max_x: bbox.max.x, max_y: bbox.max.y };
    if !bounds.min_x.is_finite()
        || !bounds.min_y.is_finite()
        || !bounds.max_x.is_finite()
        || !bounds.max_y.is_finite()
        || bounds.max_x < bounds.min_x
        || bounds.max_y < bounds.min_y
    {
        return Err(RendererError::InvalidConfig("board outline has invalid bounds".to_string()));
    }
    Ok(bounds)
}

fn copper_layers(design: &PcbDesign) -> Vec<u16> {
    let mut layers = Vec::new();
    for id in &design.stackup.layers {
        if !layers.contains(id) && design.layers.iter().any(|l| l.id == *id && l.is_copper()) {
            layers.push(*id);
        }
    }
    if layers.is_empty() {
        for layer in &design.layers {
            if layer.is_copper() && !layers.contains(&layer.id) {
                layers.push(layer.id);
            }
        }
    }
    layers
}

fn layer_visible(visible_layers: &[u16], layer: u16) -> bool {
    visible_layers.is_empty() || visible_layers.contains(&layer)
}

/// Whether a via's copper span intersects `visible_layers`.
///
/// An empty list means every layer is visible. `Via` stores only its start and
/// end layer ids, so the intermediate copper layers are derived from the
/// board's stackup order. If either endpoint is not a copper layer in the
/// stackup, only the two stored endpoints are checked.
fn via_visible(via: &pcb::Via, visible_layers: &[u16], copper: &[u16]) -> bool {
    if visible_layers.is_empty() {
        return true;
    }
    let start = copper.iter().position(|id| *id == via.layer_start);
    let end = copper.iter().position(|id| *id == via.layer_end);
    match (start, end) {
        (Some(start), Some(end)) => {
            let (first, last) = if start <= end { (start, end) } else { (end, start) };
            copper[first..=last].iter().any(|id| visible_layers.contains(id))
        }
        _ => visible_layers.contains(&via.layer_start) || visible_layers.contains(&via.layer_end),
    }
}

fn inner_copper(index: usize) -> Color {
    if index >= 1 && index <= COPPER_INNER.len() {
        COPPER_INNER[index - 1]
    } else {
        COPPER_LOOP[(index - COPPER_INNER.len() - 1) % COPPER_LOOP.len()]
    }
}

fn copper_colour(layers: &[u16], layer: u16) -> Color {
    match layers.iter().position(|id| *id == layer) {
        Some(0) => COPPER_TOP,
        Some(index) if index + 1 == layers.len() => COPPER_BOTTOM,
        Some(index) => inner_copper(index),
        None => COPPER_TOP,
    }
}

fn pad_shapes(design: &PcbDesign) -> Vec<PadShape> {
    let pad_count = design.footprints.iter().map(|footprint| footprint.pad_positions.len()).sum();
    let mut pads = Vec::with_capacity(pad_count);
    for footprint in &design.footprints {
        if !footprint.position.x.is_finite()
            || !footprint.position.y.is_finite()
            || !footprint.rotation.is_finite()
        {
            continue;
        }
        let footprint_layer = design
            .layers
            .iter()
            .find(|layer| layer.is_copper() && layer.name == footprint.layer)
            .map(|layer| layer.id);
        for pad in &footprint.pad_positions {
            if !pad.width.is_finite()
                || pad.width <= 0.0
                || !pad.height.is_finite()
                || pad.height <= 0.0
                || !pad.rotation.is_finite()
            {
                continue;
            }
            let (offset_x, offset_y) = pcb::rotate_board_xy(pad.x, pad.y, footprint.rotation);
            let center_x = footprint.position.x + offset_x;
            let center_y = footprint.position.y + offset_y;
            if !center_x.is_finite() || !center_y.is_finite() {
                continue;
            }
            let (half_width, half_height) = (pad.width / 2.0, pad.height / 2.0);
            let local = [
                (-half_width, -half_height),
                (half_width, -half_height),
                (half_width, half_height),
                (-half_width, half_height),
            ];
            let corners = local.map(|(x, y)| {
                let (offset_x, offset_y) = pcb::rotate_board_xy(x, y, pad.rotation);
                (center_x + offset_x, center_y + offset_y)
            });
            let copper_layer = match pad.pad_type {
                pcb::PadType::ThroughHole => PadCopperLayer::AllCopper,
                pcb::PadType::SurfaceMount | pcb::PadType::Tented => match footprint_layer {
                    Some(layer) => PadCopperLayer::Layer(layer),
                    None => PadCopperLayer::Always,
                },
            };
            pads.push(PadShape {
                corners,
                center: (center_x, center_y),
                drill: pad.drill,
                non_plated: pad.kind == "np_thru_hole",
                copper_layer,
            });
        }
    }
    pads
}

fn pad_visible(pad: &PadShape, visible_layers: &[u16], copper: &[u16]) -> bool {
    match pad.copper_layer {
        PadCopperLayer::Layer(layer) => layer_visible(visible_layers, layer),
        PadCopperLayer::AllCopper => {
            visible_layers.is_empty() || copper.iter().any(|id| visible_layers.contains(id))
        }
        PadCopperLayer::Always => true,
    }
}

fn pad_colour(pad: &PadShape, visible_layers: &[u16], copper: &[u16]) -> Option<Color> {
    match pad.copper_layer {
        PadCopperLayer::Layer(layer) => {
            layer_visible(visible_layers, layer).then(|| copper_colour(copper, layer))
        }
        PadCopperLayer::AllCopper => copper
            .iter()
            .find(|id| layer_visible(visible_layers, **id))
            .map(|layer| copper_colour(copper, *layer)),
        PadCopperLayer::Always => {
            Some(copper.first().map(|layer| copper_colour(copper, *layer)).unwrap_or(COPPER_TOP))
        }
    }
}

fn via_colour(via: &pcb::Via, visible_layers: &[u16], copper: &[u16]) -> Option<Color> {
    let start = copper.iter().position(|id| *id == via.layer_start);
    let end = copper.iter().position(|id| *id == via.layer_end);
    match (start, end) {
        (Some(start), Some(end)) => {
            let (first, last) = if start <= end { (start, end) } else { (end, start) };
            copper[first..=last]
                .iter()
                .find(|id| layer_visible(visible_layers, **id))
                .map(|layer| copper_colour(copper, *layer))
        }
        _ => [via.layer_start, via.layer_end]
            .into_iter()
            .find(|id| layer_visible(visible_layers, *id))
            .map(|layer| copper_colour(copper, layer)),
    }
}

fn fill_polygon(framebuffer: &mut Framebuffer, polygon: &[(f64, f64)], colour: Color) {
    if polygon.len() < 3 {
        return;
    }
    if fill_axis_aligned_rect(framebuffer, polygon, colour) {
        return;
    }
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for point in polygon {
        min_y = min_y.min(point.1);
        max_y = max_y.max(point.1);
    }
    let y_start = min_y.floor().max(0.0) as i64;
    let y_end = max_y.ceil().min(framebuffer.height() as f64) as i64;
    let mut crossings: Vec<f64> = Vec::with_capacity(polygon.len());
    let last_x = framebuffer.width() as f64 - 1.0;

    for y in y_start..y_end {
        let scan_y = y as f64 + 0.5;
        crossings.clear();
        for index in 0..polygon.len() {
            let (x1, y1) = polygon[index];
            let (x2, y2) = polygon[(index + 1) % polygon.len()];
            if (y1 > scan_y) != (y2 > scan_y) {
                let x = x1 + (scan_y - y1) * (x2 - x1) / (y2 - y1);
                if x.is_finite() {
                    crossings.push(x);
                }
            }
        }
        crossings.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        for pair in crossings.chunks_exact(2) {
            let x_start = pair[0].ceil().max(0.0);
            let x_end = pair[1].floor().min(last_x);
            if x_start > x_end {
                continue;
            }
            framebuffer.fill_span(y as u32, x_start as u32, x_end as u32 + 1, colour);
        }
    }
}

/// Fill an axis-aligned four-corner polygon with one span per row.
///
/// Copper pours produce many small rectangles, so this avoids the per-edge
/// crossing work of the general scanline fill.
fn fill_axis_aligned_rect(
    framebuffer: &mut Framebuffer,
    polygon: &[(f64, f64)],
    colour: Color,
) -> bool {
    if polygon.len() != 4 {
        return false;
    }
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &(x, y) in polygon {
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    if min_x >= max_x || min_y >= max_y {
        return false;
    }
    let has =
        |target_x: f64, target_y: f64| polygon.iter().any(|&(x, y)| x == target_x && y == target_y);
    if !has(min_x, min_y) || !has(max_x, min_y) || !has(max_x, max_y) || !has(min_x, max_y) {
        return false;
    }
    let y_start = min_y.floor().max(0.0) as i64;
    let y_end = max_y.ceil().min(framebuffer.height() as f64) as i64;
    let x_start = min_x.ceil().max(0.0);
    let x_end = max_x.floor().min(framebuffer.width() as f64 - 1.0);
    if x_start > x_end {
        return true;
    }
    for y in y_start..y_end {
        let scan_y = y as f64 + 0.5;
        if scan_y >= min_y && scan_y < max_y {
            framebuffer.fill_span(y as u32, x_start as u32, x_end as u32 + 1, colour);
        }
    }
    true
}

fn draw_thick_line(
    framebuffer: &mut Framebuffer,
    start: (f64, f64),
    end: (f64, f64),
    width: f64,
    colour: Color,
) {
    if !start.0.is_finite()
        || !start.1.is_finite()
        || !end.0.is_finite()
        || !end.1.is_finite()
        || !width.is_finite()
    {
        return;
    }
    let half = width.max(1.0) / 2.0;
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let length_squared = dx * dx + dy * dy;
    if length_squared <= f64::EPSILON {
        fill_circle(framebuffer, start.0, start.1, half, colour);
        return;
    }
    let length = length_squared.sqrt();
    let nx = -dy / length * half;
    let ny = dx / length * half;
    let quad = [
        (start.0 + nx, start.1 + ny),
        (end.0 + nx, end.1 + ny),
        (end.0 - nx, end.1 - ny),
        (start.0 - nx, start.1 - ny),
    ];
    let y_start = ((start.1.min(end.1) - half).floor() as i64).max(0);
    let y_end = ((start.1.max(end.1) + half).ceil() as i64).min(framebuffer.height() as i64);
    let last_x = framebuffer.width() as f64 - 1.0;
    let radius_squared = half * half;

    for y in y_start..y_end {
        let py = y as f64 + 0.5;
        let mut min_x = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        for (index, &(x1, y1)) in quad.iter().enumerate() {
            let (x2, y2) = quad[(index + 1) % 4];
            if (y1 <= py && py <= y2) || (y2 <= py && py <= y1) {
                if y1 == y2 {
                    min_x = min_x.min(x1).min(x2);
                    max_x = max_x.max(x1).max(x2);
                } else {
                    let x = x1 + (py - y1) * (x2 - x1) / (y2 - y1);
                    if x.is_finite() {
                        min_x = min_x.min(x);
                        max_x = max_x.max(x);
                    }
                }
            }
        }
        for (center_x, center_y) in [start, end] {
            let circle_dy = py - center_y;
            if circle_dy * circle_dy <= radius_squared {
                let circle_dx = (radius_squared - circle_dy * circle_dy).max(0.0).sqrt();
                min_x = min_x.min(center_x - circle_dx);
                max_x = max_x.max(center_x + circle_dx);
            }
        }
        if min_x > max_x {
            continue;
        }
        let x_start = (min_x - 0.5).ceil().max(0.0);
        let x_end = (max_x - 0.5).floor().min(last_x);
        if x_start <= x_end {
            framebuffer.fill_span(y as u32, x_start as u32, x_end as u32 + 1, colour);
        }
    }
}

fn fill_circle(
    framebuffer: &mut Framebuffer,
    center_x: f64,
    center_y: f64,
    radius: f64,
    colour: Color,
) {
    if !radius.is_finite() || radius <= 0.0 || !center_x.is_finite() || !center_y.is_finite() {
        return;
    }
    let y_start = ((center_y - radius).floor() as i64).max(0);
    let y_end = ((center_y + radius).ceil() as i64).min(framebuffer.height() as i64);
    let radius_squared = radius * radius;
    let last_x = framebuffer.width() as f64 - 1.0;
    for y in y_start..y_end {
        let dy = y as f64 + 0.5 - center_y;
        let remaining = radius_squared - dy * dy;
        if remaining < 0.0 {
            continue;
        }
        let span = remaining.sqrt();
        let x_start = (center_x - span - 0.5).ceil().max(0.0);
        let x_end = (center_x + span - 0.5).floor().min(last_x);
        if x_start <= x_end {
            framebuffer.fill_span(y as u32, x_start as u32, x_end as u32 + 1, colour);
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Face {
    vertices: [[f64; 3]; 3],
    colour: Color,
}

const LIGHT: [f64; 3] = [0.35, -0.55, 0.76];
/// Flat-shading brightness of a top-facing surface (`normal = +Z`).
const TOP_BRIGHTNESS: f64 = 0.45 + 0.55 * LIGHT[2];

fn add_face(faces: &mut Vec<Face>, vertices: [[f64; 3]; 3], colour: Color) {
    let u = subtract(vertices[1], vertices[0]);
    let v = subtract(vertices[2], vertices[0]);
    let Some(normal) = normalize(cross(u, v)) else {
        return;
    };
    let brightness = 0.45 + 0.55 * dot(normal, LIGHT).max(0.0);
    faces.push(Face { vertices, colour: colour.shade(brightness) });
}

fn add_quad(faces: &mut Vec<Face>, quad: [[f64; 3]; 4], colour: Color) {
    add_face(faces, [quad[0], quad[1], quad[2]], colour);
    add_face(faces, [quad[0], quad[2], quad[3]], colour);
}

fn add_board(faces: &mut Vec<Face>, design: &PcbDesign) {
    let points: Vec<(f64, f64)> =
        design.outline.points.iter().map(|point| (point.x, point.y)).collect();
    if points.len() < 3 {
        return;
    }
    let top = BOARD_THICKNESS;
    for index in 0..points.len() {
        let start = points[index];
        let end = points[(index + 1) % points.len()];
        add_quad(
            faces,
            [
                [start.0, start.1, 0.0],
                [end.0, end.1, 0.0],
                [end.0, end.1, top],
                [start.0, start.1, top],
            ],
            BOARD_FILL.shade(0.7),
        );
    }
}

fn segment_quad(start: (f64, f64), end: (f64, f64), width: f64, z: f64) -> Option<[[f64; 3]; 4]> {
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let length = (dx * dx + dy * dy).sqrt();
    if !length.is_finite() || length <= f64::EPSILON {
        return None;
    }
    let normal = (-dy / length * width / 2.0, dx / length * width / 2.0);
    Some([
        [start.0 + normal.0, start.1 + normal.1, z],
        [end.0 + normal.0, end.1 + normal.1, z],
        [end.0 - normal.0, end.1 - normal.1, z],
        [start.0 - normal.0, start.1 - normal.1, z],
    ])
}

fn add_prism(
    faces: &mut Vec<Face>,
    center: (f64, f64),
    radius: f64,
    bottom: f64,
    top: f64,
    colour: Color,
) {
    if !radius.is_finite() || radius <= 0.0 {
        return;
    }
    let corners: Vec<[f64; 3]> = (0..8)
        .map(|index| {
            let angle = std::f64::consts::TAU * index as f64 / 8.0;
            [center.0 + angle.cos() * radius, center.1 + angle.sin() * radius, top]
        })
        .collect();
    for index in 0..8 {
        let next = (index + 1) % 8;
        add_quad(
            faces,
            [
                [corners[index][0], corners[index][1], bottom],
                [corners[next][0], corners[next][1], bottom],
                corners[next],
                corners[index],
            ],
            colour,
        );
        if (1..7).contains(&index) {
            add_face(faces, [corners[0], corners[index], corners[index + 1]], colour);
        }
    }
}

fn add_disc(faces: &mut Vec<Face>, center: (f64, f64), radius: f64, z: f64, colour: Color) {
    if !radius.is_finite() || radius <= 0.0 {
        return;
    }
    let corners: Vec<[f64; 3]> = (0..8)
        .map(|index| {
            let angle = std::f64::consts::TAU * index as f64 / 8.0;
            [center.0 + angle.cos() * radius, center.1 + angle.sin() * radius, z]
        })
        .collect();
    for index in 1..7 {
        add_face(faces, [corners[0], corners[index], corners[index + 1]], colour);
    }
}

#[derive(Debug, Clone, Copy)]
struct ScreenVertex {
    x: f64,
    y: f64,
    depth: f64,
}

#[derive(Debug)]
struct Projector {
    eye: [f64; 3],
    right: [f64; 3],
    up: [f64; 3],
    forward: [f64; 3],
    factor: f64,
    aspect: f64,
    width: f64,
    height: f64,
    near: f64,
}

impl Projector {
    fn new(camera: &Camera, width: u32, height: u32) -> Result<Self, RendererError> {
        let invalid = |message: &str| RendererError::InvalidConfig(message.to_string());
        if camera.eye.iter().chain(&camera.target).chain(&camera.up).any(|v| !v.is_finite())
            || !camera.fov_y_degrees.is_finite()
            || !(1.0..179.0).contains(&camera.fov_y_degrees)
            || !camera.near.is_finite()
            || camera.near <= 0.0
            || width == 0
            || height == 0
        {
            return Err(invalid("camera parameters are invalid"));
        }
        let forward = normalize(subtract(camera.target, camera.eye))
            .ok_or_else(|| invalid("camera eye and target coincide"))?;
        let right = normalize(cross(forward, camera.up))
            .ok_or_else(|| invalid("camera up is parallel to its view direction"))?;
        let up = cross(right, forward);
        Ok(Self {
            eye: camera.eye,
            right,
            up,
            forward,
            factor: 1.0 / (camera.fov_y_degrees.to_radians() / 2.0).tan(),
            aspect: width as f64 / height as f64,
            width: width as f64,
            height: height as f64,
            near: camera.near,
        })
    }

    fn project(&self, vertices: [[f64; 3]; 3]) -> Option<[ScreenVertex; 3]> {
        Some([
            self.project_point(vertices[0])?,
            self.project_point(vertices[1])?,
            self.project_point(vertices[2])?,
        ])
    }

    fn project_point(&self, vertex: [f64; 3]) -> Option<ScreenVertex> {
        let relative = subtract(vertex, self.eye);
        let x = dot(relative, self.right);
        let y = dot(relative, self.up);
        let depth = dot(relative, self.forward);
        if depth <= self.near {
            return None;
        }
        Some(ScreenVertex {
            x: (0.5 + x * self.factor / (self.aspect * depth) * 0.5) * self.width,
            y: (0.5 - y * self.factor / depth * 0.5) * self.height,
            depth,
        })
    }

    /// Camera-space depth of the world plane `z = plane_z` under a screen
    /// pixel. Returns `None` when the pixel ray is parallel to the plane or
    /// meets it behind the near plane.
    fn depth_on_z_plane(&self, screen_x: f64, screen_y: f64, plane_z: f64) -> Option<f64> {
        let nx = (screen_x / self.width - 0.5) * 2.0;
        let ny = (0.5 - screen_y / self.height) * 2.0;
        let x_ratio = nx * self.aspect / self.factor;
        let y_ratio = ny / self.factor;
        let dir_z = self.right[2] * x_ratio + self.up[2] * y_ratio + self.forward[2];
        if !dir_z.is_finite() || dir_z.abs() < 1e-12 {
            return None;
        }
        let depth = (plane_z - self.eye[2]) / dir_z;
        (depth.is_finite() && depth > self.near).then_some(depth)
    }
}

fn rasterize(
    framebuffer: &mut Framebuffer,
    depth_buffer: &mut [f64],
    vertices: [ScreenVertex; 3],
    colour: Color,
) {
    let area = edge(vertices[0], vertices[1], vertices[2]);
    if area.abs() < 1e-9 {
        return;
    }
    let min_x = vertices.iter().map(|v| v.x).fold(f64::INFINITY, f64::min);
    let max_x = vertices.iter().map(|v| v.x).fold(f64::NEG_INFINITY, f64::max);
    let min_y = vertices.iter().map(|v| v.y).fold(f64::INFINITY, f64::min);
    let max_y = vertices.iter().map(|v| v.y).fold(f64::NEG_INFINITY, f64::max);
    let x_start = min_x.floor().max(0.0) as u32;
    let x_end = max_x.ceil().min(framebuffer.width() as f64 - 1.0) as u32;
    let y_start = min_y.floor().max(0.0) as u32;
    let y_end = max_y.ceil().min(framebuffer.height() as f64 - 1.0) as u32;

    for y in y_start..=y_end {
        for x in x_start..=x_end {
            let sample = ScreenVertex { x: x as f64 + 0.5, y: y as f64 + 0.5, depth: 0.0 };
            let w0 = edge(vertices[1], vertices[2], sample) / area;
            let w1 = edge(vertices[2], vertices[0], sample) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 < -1e-9 || w1 < -1e-9 || w2 < -1e-9 {
                continue;
            }
            let depth = w0 * vertices[0].depth + w1 * vertices[1].depth + w2 * vertices[2].depth;
            let index = (y as usize) * (framebuffer.width() as usize) + x as usize;
            if depth < depth_buffer[index] {
                depth_buffer[index] = depth;
                framebuffer.set_pixel(x, y, colour);
            }
        }
    }
}

/// Rasterize a polygon lying on the horizontal world plane `z`.
///
/// The polygon is projected to screen space and filled with the even-odd
/// scanline rule. Each covered pixel gets its exact camera-space depth from
/// the plane equation, so large copper pours need no triangulation and stay
/// consistent with the depth of the small copper faces.
fn rasterize_flat_polygon(
    framebuffer: &mut Framebuffer,
    depth_buffer: &mut [f64],
    projector: &Projector,
    points: &[(f64, f64)],
    z: f64,
    colour: Color,
) {
    if points.len() < 3 || points.iter().any(|&(x, y)| !x.is_finite() || !y.is_finite()) {
        return;
    }
    let mut screen: Vec<(f64, f64)> = Vec::with_capacity(points.len());
    for &(x, y) in points {
        let Some(vertex) = projector.project_point([x, -y, z]) else {
            return;
        };
        if !vertex.x.is_finite() || !vertex.y.is_finite() {
            return;
        }
        screen.push((vertex.x, vertex.y));
    }
    let min_y = screen.iter().map(|point| point.1).fold(f64::INFINITY, f64::min);
    let max_y = screen.iter().map(|point| point.1).fold(f64::NEG_INFINITY, f64::max);
    let y_start = min_y.floor().max(0.0) as i64;
    let y_end = max_y.ceil().min(framebuffer.height() as f64) as i64;
    let last_x = framebuffer.width() as f64 - 1.0;
    let mut crossings = Vec::with_capacity(screen.len());
    for y in y_start..y_end {
        let scan_y = y as f64 + 0.5;
        crossings.clear();
        for index in 0..screen.len() {
            let (x1, y1) = screen[index];
            let (x2, y2) = screen[(index + 1) % screen.len()];
            if (y1 > scan_y) != (y2 > scan_y) {
                let x = x1 + (scan_y - y1) * (x2 - x1) / (y2 - y1);
                if x.is_finite() {
                    crossings.push(x);
                }
            }
        }
        crossings.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        for pair in crossings.chunks_exact(2) {
            let start_x = pair[0].ceil().max(0.0);
            let end_x = pair[1].floor().min(last_x);
            if start_x > end_x {
                continue;
            }
            for x in start_x as u32..=end_x as u32 {
                let Some(pixel_depth) =
                    projector.depth_on_z_plane(x as f64 + 0.5, y as f64 + 0.5, z)
                else {
                    continue;
                };
                let index = y as usize * framebuffer.width() as usize + x as usize;
                if pixel_depth < depth_buffer[index] {
                    depth_buffer[index] = pixel_depth;
                    framebuffer.set_pixel(x, y as u32, colour);
                }
            }
        }
    }
}

fn edge(a: ScreenVertex, b: ScreenVertex, point: ScreenVertex) -> f64 {
    (point.x - a.x) * (b.y - a.y) - (point.y - a.y) * (b.x - a.x)
}

fn subtract(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normalize(vector: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot(vector, vector).sqrt();
    if !length.is_finite() || length <= f64::EPSILON {
        return None;
    }
    Some([vector[0] / length, vector[1] / length, vector[2] / length])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BoardTransform, BoardView, Renderer, RendererConfig, WindowConfig};
    use core::{LayerKind, PcbLayer, Point, Stackup};

    const WIDTH: u32 = 160;
    const HEIGHT: u32 = 120;

    /// A blank two-layer board with one horizontal F.Cu track and one
    /// horizontal B.Cu track. There are no pads or vias, so a pixel probe at
    /// either track only sees that track (or the board background).
    fn two_layer_design() -> PcbDesign {
        PcbDesign {
            outline: core::PcbOutline::rectangle(20.0, 16.0),
            layers: vec![
                PcbLayer::new(0, "F.Cu", LayerKind::Copper),
                PcbLayer::new(1, "B.Cu", LayerKind::Copper),
            ],
            stackup: Stackup { layers: vec![0, 1] },
            tracks: vec![
                pcb::Track {
                    layer: 0,
                    width: 0.6,
                    path: vec![Point::new(3.0, 12.0), Point::new(17.0, 12.0)],
                    ..pcb::Track::default()
                },
                pcb::Track {
                    layer: 1,
                    width: 0.6,
                    path: vec![Point::new(3.0, 4.0), Point::new(17.0, 4.0)],
                    ..pcb::Track::default()
                },
            ],
            ..PcbDesign::default()
        }
    }

    fn render(design: &PcbDesign, view: &BoardView) -> Renderer {
        let mut renderer = Renderer::new(RendererConfig {
            window: WindowConfig::new("palette-test", WIDTH, HEIGHT),
            ..RendererConfig::default()
        })
        .expect("test renderer");
        renderer.render_pcb_view(design, view.clone()).expect("2D render");
        renderer
    }

    fn probe(
        design: &PcbDesign,
        view: &BoardView,
        renderer: &Renderer,
        board: (f64, f64),
    ) -> Color {
        let transform =
            BoardTransform::for_view(design, WIDTH, HEIGHT, view.clone()).expect("board transform");
        let [x, y] = transform.board_to_pixel(board.0, board.1);
        renderer
            .framebuffer()
            .pixel(x.round() as u32, y.round() as u32)
            .expect("probe pixel is inside the image")
    }

    fn has_colour(renderer: &Renderer, colour: Color) -> bool {
        renderer
            .framebuffer()
            .pixels()
            .chunks_exact(4)
            .any(|pixel| pixel[0] == colour.r && pixel[1] == colour.g && pixel[2] == colour.b)
    }

    #[test]
    fn two_d_draws_front_and_back_copper_in_kicad_colours() {
        let design = two_layer_design();
        let view = BoardView::default();
        let renderer = render(&design, &view);

        assert_eq!(COPPER_TOP, Color::rgb(200, 52, 52));
        assert_eq!(COPPER_BOTTOM, Color::rgb(77, 127, 196));
        assert_eq!(probe(&design, &view, &renderer, (10.0, 12.0)), COPPER_TOP);
        assert_eq!(probe(&design, &view, &renderer, (10.0, 4.0)), COPPER_BOTTOM);
    }

    #[test]
    fn hiding_front_copper_removes_its_tracks_and_keeps_back_copper() {
        let design = two_layer_design();
        let view = BoardView { visible_layers: vec![1], ..BoardView::default() };
        let renderer = render(&design, &view);

        assert_eq!(probe(&design, &view, &renderer, (10.0, 12.0)), BACKGROUND);
        assert_eq!(probe(&design, &view, &renderer, (10.0, 4.0)), COPPER_BOTTOM);
        assert!(!has_colour(&renderer, COPPER_TOP), "hidden F.Cu should draw no red pixels");
    }

    #[test]
    fn empty_visible_layers_shows_every_copper_layer() {
        let design = two_layer_design();
        let view = BoardView { visible_layers: Vec::new(), ..BoardView::default() };
        let renderer = render(&design, &view);

        assert_eq!(probe(&design, &view, &renderer, (10.0, 12.0)), COPPER_TOP);
        assert_eq!(probe(&design, &view, &renderer, (10.0, 4.0)), COPPER_BOTTOM);
    }

    #[test]
    fn via_is_visible_when_any_layer_in_its_span_is_visible() {
        let mut design = two_layer_design();
        design.tracks.clear();
        design.vias = vec![pcb::Via {
            position: Point::new(10.0, 8.0),
            layer_start: 0,
            layer_end: 1,
            diameter: 1.2,
            drill: 0.5,
            ..pcb::Via::default()
        }];

        let all = BoardView::default();
        let renderer = render(&design, &all);
        assert_eq!(probe(&design, &all, &renderer, (10.0, 8.0)), VIA_HOLE);
        assert!(has_colour(&renderer, COPPER_TOP), "via ring should use F.Cu colour");

        let back_only = BoardView { visible_layers: vec![1], ..BoardView::default() };
        let renderer = render(&design, &back_only);
        assert!(has_colour(&renderer, VIA_HOLE), "via hole is visible with B.Cu only");
        assert!(has_colour(&renderer, COPPER_BOTTOM), "via ring should use B.Cu colour");
        assert!(!has_colour(&renderer, COPPER_TOP), "hidden F.Cu should not colour the via");

        let unrelated = BoardView { visible_layers: vec![7], ..BoardView::default() };
        let renderer = render(&design, &unrelated);
        assert!(!has_colour(&renderer, VIA_HOLE));
    }

    #[test]
    fn surface_mount_pads_follow_the_visible_copper_layer() {
        let mut design = two_layer_design();
        design.tracks.clear();
        design.footprints = vec![
            pcb::Footprint {
                name: "R_F".into(),
                reference_designator: "R1".into(),
                layer: "F.Cu".into(),
                position: Point::new(5.0, 8.0),
                pad_positions: vec![pcb::PadPosition {
                    width: 2.0,
                    height: 2.0,
                    pad_type: pcb::PadType::SurfaceMount,
                    ..pcb::PadPosition::default()
                }],
                ..pcb::Footprint::default()
            },
            pcb::Footprint {
                name: "R_B".into(),
                reference_designator: "R2".into(),
                layer: "B.Cu".into(),
                position: Point::new(15.0, 8.0),
                pad_positions: vec![pcb::PadPosition {
                    width: 2.0,
                    height: 2.0,
                    pad_type: pcb::PadType::SurfaceMount,
                    ..pcb::PadPosition::default()
                }],
                ..pcb::Footprint::default()
            },
        ];

        let front_only = BoardView { visible_layers: vec![0], ..BoardView::default() };
        let renderer = render(&design, &front_only);
        assert_eq!(probe(&design, &front_only, &renderer, (5.0, 8.0)), COPPER_TOP);
        assert_eq!(probe(&design, &front_only, &renderer, (15.0, 8.0)), BACKGROUND);

        let back_only = BoardView { visible_layers: vec![1], ..BoardView::default() };
        let renderer = render(&design, &back_only);
        assert_eq!(probe(&design, &back_only, &renderer, (5.0, 8.0)), BACKGROUND);
        assert_eq!(probe(&design, &back_only, &renderer, (15.0, 8.0)), COPPER_BOTTOM);
    }

    #[test]
    fn non_copper_layers_filter_graphics_and_the_outline() {
        let mut design = two_layer_design();
        design.tracks.clear();
        design.layers.push(PcbLayer::new(37, "F.SilkS", LayerKind::SilkScreen));
        design.layers.push(PcbLayer::new(44, "Edge.Cuts", LayerKind::Mechanical));
        design.graphics.push(pcb::BoardGraphic {
            layer: 37,
            width: 1.0,
            kind: pcb::BoardGraphicKind::Line {
                start: Point::new(2.0, 8.0),
                end: Point::new(18.0, 8.0),
            },
            ..pcb::BoardGraphic::default()
        });

        let all_visible = BoardView { visible_layers: vec![0, 37, 44], ..BoardView::default() };
        let renderer = render(&design, &all_visible);
        assert!(has_colour(&renderer, F_SILK_COLOR));
        assert!(has_colour(&renderer, BOARD_EDGE));

        let silk_hidden = BoardView { visible_layers: vec![0, 44], ..BoardView::default() };
        let renderer = render(&design, &silk_hidden);
        assert!(!has_colour(&renderer, F_SILK_COLOR));
        assert!(!has_colour(&renderer, GRAPHIC_COLOR));
        assert!(has_colour(&renderer, BOARD_EDGE));

        let edge_hidden = BoardView { visible_layers: vec![0, 37], ..BoardView::default() };
        let renderer = render(&design, &edge_hidden);
        assert!(!has_colour(&renderer, BOARD_EDGE));

        let none_visible = BoardView { visible_layers: vec![u16::MAX], ..BoardView::default() };
        let renderer = render(&design, &none_visible);
        assert!(!has_colour(&renderer, GRAPHIC_COLOR));
        assert!(!has_colour(&renderer, BOARD_EDGE));
    }

    #[test]
    fn footprint_silkscreen_and_reference_text_follow_the_layer_filter() {
        let mut design = two_layer_design();
        design.tracks.clear();
        design.layers.push(PcbLayer::new(37, "F.SilkS", LayerKind::SilkScreen));
        design.layers.push(PcbLayer::new(44, "Edge.Cuts", LayerKind::Mechanical));
        design.footprints.push(pcb::Footprint {
            name: "R_0603".into(),
            reference_designator: "R1".into(),
            layer: "F.Cu".into(),
            position: Point::new(10.0, 8.0),
            graphics: vec![pcb::BoardGraphic {
                layer: 37,
                width: 0.6,
                kind: pcb::BoardGraphicKind::Line {
                    start: Point::new(-4.0, 0.0),
                    end: Point::new(4.0, 0.0),
                },
                ..pcb::BoardGraphic::default()
            }],
            reference_text: Some(pcb::FootprintText {
                position: Point::new(0.0, -2.5),
                rotation: 0.0,
                size: 1.5,
                thickness: 0.0,
                text_polygons: Vec::new(),
                layer: 37,
                hidden: false,
            }),
            ..pcb::Footprint::default()
        });

        let visible = BoardView { visible_layers: vec![0, 37, 44], ..BoardView::default() };
        let renderer = render(&design, &visible);
        assert_eq!(probe(&design, &visible, &renderer, (10.0, 8.0)), F_SILK_COLOR);
        assert!(has_colour(&renderer, F_SILK_COLOR));

        let hidden = BoardView { visible_layers: vec![0, 44], ..BoardView::default() };
        let renderer = render(&design, &hidden);
        assert!(!has_colour(&renderer, F_SILK_COLOR));
        assert_eq!(probe(&design, &hidden, &renderer, (10.0, 8.0)), BACKGROUND);

        let mut text_only = design.clone();
        text_only.footprints[0].graphics.clear();
        let renderer = render(&text_only, &visible);
        assert!(has_colour(&renderer, F_SILK_COLOR), "visible reference text should draw");

        let mut hidden_text = text_only.clone();
        hidden_text.footprints[0].reference_text.as_mut().expect("reference text").hidden = true;
        let renderer = render(&hidden_text, &visible);
        assert!(!has_colour(&renderer, F_SILK_COLOR), "hidden field text should not draw");
    }

    fn has_red_copper(renderer: &Renderer) -> bool {
        renderer.framebuffer().pixels().chunks_exact(4).any(|pixel| {
            pixel[0] as i32 > pixel[1] as i32 + 40 && pixel[0] as i32 > pixel[2] as i32 + 40
        })
    }

    fn has_blue_copper(renderer: &Renderer) -> bool {
        renderer
            .framebuffer()
            .pixels()
            .chunks_exact(4)
            .any(|pixel| pixel[2] as i32 > pixel[0] as i32 + 40)
    }

    #[test]
    fn three_d_honours_the_visible_layer_filter() {
        let design = two_layer_design();
        let mut renderer = Renderer::new(RendererConfig {
            window: WindowConfig::new("3d-filter", WIDTH, HEIGHT),
            ..RendererConfig::default()
        })
        .expect("renderer");
        renderer
            .render_pcb_with_view(&design, crate::ViewMode::ThreeD, BoardView::default())
            .expect("3D render");
        assert!(has_red_copper(&renderer));
        assert!(has_blue_copper(&renderer));

        renderer
            .render_pcb_with_view(
                &design,
                crate::ViewMode::ThreeD,
                BoardView { visible_layers: vec![1], ..BoardView::default() },
            )
            .expect("3D render");
        assert!(!has_red_copper(&renderer), "hidden F.Cu should draw no red copper in 3D");
        assert!(has_blue_copper(&renderer), "visible B.Cu should still draw blue copper in 3D");
    }

    #[test]
    fn three_d_draws_a_large_zone_fill() {
        let mut design = two_layer_design();
        design.tracks.clear();
        let teeth = 400usize;
        let mut points = vec![Point::new(5.0, 5.0), Point::new(15.0, 5.0), Point::new(15.0, 11.0)];
        for index in 0..teeth {
            let x = 14.0 - index as f64 * 8.0 / teeth as f64;
            let y = if index % 2 == 0 { 13.0 } else { 11.0 };
            points.push(Point::new(x, y));
        }
        points.push(Point::new(5.0, 11.0));
        design.zones.push(pcb::BoardZone {
            layers: vec![0],
            polygons: vec![vec![
                Point::new(4.0, 4.0),
                Point::new(16.0, 4.0),
                Point::new(16.0, 14.0),
                Point::new(4.0, 14.0),
            ]],
            fills: vec![pcb::ZoneFill { layer: Some(0), points, island: false }],
            ..pcb::BoardZone::default()
        });
        let mut renderer = Renderer::new(RendererConfig {
            window: WindowConfig::new("3d-fill", WIDTH, HEIGHT),
            ..RendererConfig::default()
        })
        .expect("renderer");
        renderer
            .render_pcb_with_view(&design, crate::ViewMode::ThreeD, BoardView::default())
            .expect("3D render");
        let fill_colour = COPPER_TOP.shade(0.8).shade(TOP_BRIGHTNESS);
        assert!(has_colour(&renderer, fill_colour), "3D should draw the zone fill");
    }

    #[test]
    fn board_text_uses_the_stroke_font_at_its_specified_size() {
        let mut design = two_layer_design();
        design.tracks.clear();
        design.layers.push(PcbLayer::new(37, "F.SilkS", LayerKind::SilkScreen));
        design.graphics.push(pcb::BoardGraphic {
            layer: 37,
            width: 0.15,
            text_size: 1.0,
            kind: pcb::BoardGraphicKind::Text {
                text: "RAG".to_string(),
                position: Point::new(10.0, 8.0),
                rotation: 0.0,
            },
            ..pcb::BoardGraphic::default()
        });
        let view = BoardView { visible_layers: vec![0, 37], ..BoardView::default() };
        let small = render(&design, &view);
        let small_pixels = small
            .framebuffer()
            .pixels()
            .chunks_exact(4)
            .filter(|pixel| pixel[..3] == [F_SILK_COLOR.r, F_SILK_COLOR.g, F_SILK_COLOR.b])
            .count();
        assert!(small_pixels > 10, "stroke text should draw on the silk layer");

        design.graphics[0].text_size = 2.0;
        design.graphics[0].width = 0.3;
        let large = render(&design, &view);
        let large_pixels = large
            .framebuffer()
            .pixels()
            .chunks_exact(4)
            .filter(|pixel| pixel[..3] == [F_SILK_COLOR.r, F_SILK_COLOR.g, F_SILK_COLOR.b])
            .count();
        assert!(large_pixels > small_pixels, "larger text should cover more pixels");
    }

    #[test]
    fn footprint_user_text_and_outline_field_text_draw() {
        let mut base = two_layer_design();
        base.tracks.clear();
        base.layers.push(PcbLayer::new(37, "F.SilkS", LayerKind::SilkScreen));
        let view = BoardView { visible_layers: vec![0, 37], ..BoardView::default() };

        let mut outline_field = base.clone();
        outline_field.footprints.push(pcb::Footprint {
            reference_designator: "R1".into(),
            layer: "F.Cu".into(),
            position: Point::new(10.0, 8.0),
            reference_text: Some(pcb::FootprintText {
                position: Point::new(0.0, -2.0),
                layer: 37,
                text_polygons: vec![vec![
                    Point::new(-1.0, -3.0),
                    Point::new(1.0, -3.0),
                    Point::new(1.0, -1.0),
                    Point::new(-1.0, -1.0),
                ]],
                ..pcb::FootprintText::default()
            }),
            ..pcb::Footprint::default()
        });
        let renderer = render(&outline_field, &view);
        assert_eq!(probe(&outline_field, &view, &renderer, (10.0, 6.0)), F_SILK_COLOR);

        let mut user_outline = base.clone();
        user_outline.footprints.push(pcb::Footprint {
            reference_designator: "R1".into(),
            layer: "F.Cu".into(),
            position: Point::new(10.0, 8.0),
            graphics: vec![pcb::BoardGraphic {
                layer: 37,
                text_size: 1.0,
                text_polygons: vec![vec![
                    Point::new(-1.0, 1.0),
                    Point::new(1.0, 1.0),
                    Point::new(1.0, 3.0),
                    Point::new(-1.0, 3.0),
                ]],
                kind: pcb::BoardGraphicKind::Text {
                    text: "X".to_string(),
                    position: Point::new(0.0, 2.0),
                    rotation: 0.0,
                },
                ..pcb::BoardGraphic::default()
            }],
            ..pcb::Footprint::default()
        });
        let renderer = render(&user_outline, &view);
        assert_eq!(probe(&user_outline, &view, &renderer, (10.0, 10.0)), F_SILK_COLOR);

        let mut user_stroke = base.clone();
        user_stroke.footprints.push(pcb::Footprint {
            reference_designator: "R1".into(),
            layer: "F.Cu".into(),
            position: Point::new(10.0, 8.0),
            graphics: vec![pcb::BoardGraphic {
                layer: 37,
                width: 0.3,
                text_size: 2.0,
                kind: pcb::BoardGraphicKind::Text {
                    text: "A".to_string(),
                    position: Point::new(0.0, 2.0),
                    rotation: 0.0,
                },
                ..pcb::BoardGraphic::default()
            }],
            ..pcb::Footprint::default()
        });
        let renderer = render(&user_stroke, &view);
        assert!(has_colour(&renderer, F_SILK_COLOR), "footprint user text should draw");
    }

    #[test]
    fn board_text_render_cache_polygons_are_filled_on_the_text_layer() {
        let mut design = two_layer_design();
        design.tracks.clear();
        design.layers.push(PcbLayer::new(37, "F.SilkS", LayerKind::SilkScreen));
        design.graphics.push(pcb::BoardGraphic {
            layer: 37,
            text_size: 1.0,
            text_polygons: vec![vec![
                Point::new(8.0, 6.0),
                Point::new(12.0, 6.0),
                Point::new(12.0, 10.0),
                Point::new(8.0, 10.0),
            ]],
            kind: pcb::BoardGraphicKind::Text {
                text: "OUTLINE".to_string(),
                position: Point::new(10.0, 8.0),
                rotation: 0.0,
            },
            ..pcb::BoardGraphic::default()
        });
        let view = BoardView { visible_layers: vec![0, 37], ..BoardView::default() };
        let renderer = render(&design, &view);
        assert_eq!(probe(&design, &view, &renderer, (10.0, 8.0)), F_SILK_COLOR);
    }
}
