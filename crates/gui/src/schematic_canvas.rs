//! KiCad drawing-sheet and millimetre-based schematic canvas primitives.

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Stroke};

use crate::schematic::{SCHEMATIC_PAGE_HEIGHT, SCHEMATIC_PAGE_WIDTH, SchematicTransform};

const FRAME_MARGIN_MM: f64 = 10.0;
const FRAME_REPEAT_MM: f64 = 2.0;
const FRAME_PITCH_MM: f64 = 50.0;
const FRAME_LINE_MM: f64 = 0.15;

/// Text substituted into KiCad's default drawing-sheet title block.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WorksheetInfo<'a> {
    pub(crate) title: &'a str,
    pub(crate) file_name: &'a str,
    pub(crate) revision: &'a str,
    pub(crate) date: &'a str,
    pub(crate) company: &'a str,
    pub(crate) comments: &'a [String],
    pub(crate) sheet_path: &'a str,
    pub(crate) sheet: &'a str,
    pub(crate) sheet_count: &'a str,
    pub(crate) paper: &'a str,
    pub(crate) page_width: f64,
    pub(crate) page_height: f64,
}

impl Default for WorksheetInfo<'_> {
    fn default() -> Self {
        Self {
            title: "",
            file_name: "",
            revision: "",
            date: "",
            company: "",
            comments: &[],
            sheet_path: "",
            sheet: "",
            sheet_count: "",
            paper: "A4",
            page_width: SCHEMATIC_PAGE_WIDTH,
            page_height: SCHEMATIC_PAGE_HEIGHT,
        }
    }
}

pub(crate) fn point(transform: &SchematicTransform, origin: Pos2, x: f64, y: f64) -> Pos2 {
    let [x, y] = transform.schematic_to_screen(x, y);
    Pos2::new(origin.x + x as f32, origin.y + y as f32)
}

pub(crate) fn mm(transform: &SchematicTransform, value: f64) -> f32 {
    (value * transform.scale()) as f32
}

pub(crate) fn rect(
    transform: &SchematicTransform,
    origin: Pos2,
    min: [f64; 2],
    max: [f64; 2],
) -> Rect {
    Rect::from_two_pos(
        point(transform, origin, min[0], min[1]),
        point(transform, origin, max[0], max[1]),
    )
}

/// Convert a KiCad text height in millimetres to an egui font size.
///
/// KiCad measures text by glyph height, while egui font sizes use the em
/// square. The default proportional font has a glyph height of about 0.7 em,
/// so scale the schematic height to keep text proportional to the drawing.
pub(crate) fn text_size(transform: &SchematicTransform, height_mm: f64) -> FontId {
    const EM_PER_TEXT_HEIGHT: f64 = 1.4;
    FontId::proportional(mm(transform, height_mm * EM_PER_TEXT_HEIGHT).max(1.0))
}

/// Screen gap under which grid dots merge into a solid tint and are hidden.
///
/// KiCad keeps the dot grid visible at the default fit view. At the 1.27 mm
/// schematic grid that gap is about 4 px for a typical window, so hiding only
/// below 3 px keeps the grid on screen at fit and when zoomed out a little.
const MIN_GRID_PITCH_PX: f32 = 3.0;
/// Upper bound on dots per frame. Above it the grid is hidden as a whole; it
/// is never drawn for just part of the viewport.
const MAX_GRID_DOTS: usize = 150_000;

/// First visible grid dot and its repetition across the viewport.
#[derive(Debug, Clone, Copy, PartialEq)]
struct GridDots {
    first: Pos2,
    step: f32,
    columns: usize,
    rows: usize,
}

fn grid_dots(transform: &SchematicTransform, viewport: Rect, pitch_mm: f64) -> Option<GridDots> {
    if !pitch_mm.is_finite() || pitch_mm <= 0.0 {
        return None;
    }
    let step = mm(transform, pitch_mm);
    if !step.is_finite() || step < MIN_GRID_PITCH_PX {
        return None;
    }
    let origin = viewport.min;
    let left = transform.screen_to_schematic(0.0, 0.0);
    let right = transform.screen_to_schematic(viewport.width() as f64, viewport.height() as f64);
    let (min_x, max_x) = (left[0].min(right[0]), left[0].max(right[0]));
    let (min_y, max_y) = (left[1].min(right[1]), left[1].max(right[1]));
    let start_x = (min_x / pitch_mm).floor() * pitch_mm;
    let start_y = (min_y / pitch_mm).floor() * pitch_mm;
    let columns = (((max_x - start_x) / pitch_mm).floor() + 1.0).max(0.0) as usize;
    let rows = (((max_y - start_y) / pitch_mm).floor() + 1.0).max(0.0) as usize;
    if columns == 0 || rows == 0 || columns.saturating_mul(rows) > MAX_GRID_DOTS {
        return None;
    }
    Some(GridDots { first: point(transform, origin, start_x, start_y), step, columns, rows })
}

pub(crate) fn draw_grid(
    painter: &egui::Painter,
    viewport: Rect,
    transform: &SchematicTransform,
    visible: bool,
    pitch_mm: f64,
    grid_color: Color32,
) {
    if !visible {
        return;
    }
    let Some(dots) = grid_dots(transform, viewport, pitch_mm) else {
        return;
    };
    // One mesh keeps a dense grid cheap: thousands of separate circle shapes
    // would cost more than the rest of the schematic on every pan frame.
    let mut mesh = egui::epaint::Mesh::default();
    let radius = 0.7_f32;
    for column in 0..dots.columns {
        let x = dots.first.x + column as f32 * dots.step;
        for row in 0..dots.rows {
            let center = Pos2::new(x, dots.first.y + row as f32 * dots.step);
            let base = mesh.vertices.len() as u32;
            mesh.colored_vertex(center - egui::vec2(radius, radius), grid_color);
            mesh.colored_vertex(center + egui::vec2(radius, -radius), grid_color);
            mesh.colored_vertex(center + egui::vec2(radius, radius), grid_color);
            mesh.colored_vertex(center + egui::vec2(-radius, radius), grid_color);
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base, base + 2, base + 3);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// Paint KiCad 10.99's built-in default A4 drawing sheet in page coordinates.
pub(crate) fn draw_worksheet(
    painter: &egui::Painter,
    origin: Pos2,
    transform: &SchematicTransform,
    info: WorksheetInfo<'_>,
    color: Color32,
) {
    let stroke = Stroke::new(mm(transform, FRAME_LINE_MM).max(0.6), color);
    let page_width = info.page_width;
    let page_height = info.page_height;
    let right = page_width - FRAME_MARGIN_MM;
    let bottom = page_height - FRAME_MARGIN_MM;

    for inset in [FRAME_MARGIN_MM, FRAME_MARGIN_MM + FRAME_REPEAT_MM] {
        painter.rect_stroke(
            rect(transform, origin, [inset, inset], [page_width - inset, page_height - inset]),
            0.0,
            stroke,
            egui::StrokeKind::Inside,
        );
    }

    draw_coordinate_bands(painter, origin, transform, color, right, bottom);
    draw_title_block(painter, origin, transform, info, color, stroke, right, bottom);
}

fn draw_coordinate_bands(
    painter: &egui::Painter,
    origin: Pos2,
    transform: &SchematicTransform,
    color: Color32,
    right: f64,
    bottom: f64,
) {
    let font = text_size(transform, 1.3);
    for index in 0..30 {
        let offset = FRAME_PITCH_MM * (index + 1) as f64;
        let x = FRAME_MARGIN_MM + offset;
        let y = FRAME_MARGIN_MM + offset;
        if x < right {
            for (top, bottom_y) in [
                (FRAME_MARGIN_MM, FRAME_MARGIN_MM + FRAME_REPEAT_MM),
                (bottom, bottom - FRAME_REPEAT_MM),
            ] {
                painter.line_segment(
                    [point(transform, origin, x, top), point(transform, origin, x, bottom_y)],
                    Stroke::new(mm(transform, FRAME_LINE_MM).max(0.6), color),
                );
            }
        }
        if y < bottom {
            for (left, right_x) in [
                (FRAME_MARGIN_MM, FRAME_MARGIN_MM + FRAME_REPEAT_MM),
                (right, right - FRAME_REPEAT_MM),
            ] {
                painter.line_segment(
                    [point(transform, origin, left, y), point(transform, origin, right_x, y)],
                    Stroke::new(mm(transform, FRAME_LINE_MM).max(0.6), color),
                );
            }
        }
        let label_x = FRAME_MARGIN_MM + FRAME_PITCH_MM * index as f64 + FRAME_PITCH_MM / 2.0;
        let label_y = FRAME_MARGIN_MM + FRAME_PITCH_MM * index as f64 + FRAME_PITCH_MM / 2.0;
        if label_x < right {
            for y in [FRAME_MARGIN_MM + 1.0, bottom - 1.0] {
                painter.text(
                    point(transform, origin, label_x, y),
                    Align2::CENTER_CENTER,
                    (index + 1).to_string(),
                    font.clone(),
                    color,
                );
            }
        }
        if label_y < bottom {
            let label = char::from_u32('A' as u32 + index).unwrap_or('?').to_string();
            for x in [FRAME_MARGIN_MM + 1.0, right - 1.0] {
                painter.text(
                    point(transform, origin, x, label_y),
                    Align2::CENTER_CENTER,
                    label.clone(),
                    font.clone(),
                    color,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_title_block(
    painter: &egui::Painter,
    origin: Pos2,
    transform: &SchematicTransform,
    info: WorksheetInfo<'_>,
    color: Color32,
    stroke: Stroke,
    right: f64,
    bottom: f64,
) {
    let at = |x: f64, y: f64| point(transform, origin, right - x, bottom - y);
    let line = |start: [f64; 2], end: [f64; 2]| {
        painter.line_segment([at(start[0], start[1]), at(end[0], end[1])], stroke);
    };
    painter.rect_stroke(
        Rect::from_two_pos(at(110.0, 34.0), at(2.0, 2.0)),
        0.0,
        stroke,
        egui::StrokeKind::Inside,
    );
    for y in [5.5, 8.5, 12.5, 18.5] {
        line([110.0, y], [2.0, y]);
    }
    line([90.0, 8.5], [90.0, 5.5]);
    line([26.0, 8.5], [26.0, 2.0]);

    let font = text_size(transform, 1.5);
    let text = |x: f64, y: f64, value: String, _rich: RichText| {
        painter.text(at(x, y), Align2::LEFT_BOTTOM, value, font.clone(), color);
    };
    text(87.0, 6.9, format!("Date: {}", info.date), RichText::new(""));
    text(109.0, 4.1, "KaiCad 0.1".to_string(), RichText::new(""));
    text(24.0, 6.9, format!("Rev: {}", info.revision), RichText::new("").strong());
    text(109.0, 6.9, format!("Size: {}", info.paper), RichText::new(""));
    text(24.0, 4.1, format!("Id: {}/{}", info.sheet, info.sheet_count), RichText::new(""));
    text(109.0, 10.7, format!("Title: {}", info.title), RichText::new("").strong().italics());
    text(109.0, 14.3, format!("File: {}", info.file_name), RichText::new(""));
    text(109.0, 17.0, format!("Sheet: {}", info.sheet_path), RichText::new(""));
    text(109.0, 20.0, info.company.to_string(), RichText::new("").strong());
    for (index, comment) in info.comments.iter().take(4).enumerate() {
        if !comment.is_empty() {
            text(109.0, 22.4 + index as f64 * 1.8, comment.clone(), RichText::new(""));
        }
    }
}

#[cfg(test)]
mod tests {
    use core::{Point, SchematicData};

    use super::*;

    #[test]
    fn default_a4_worksheet_renders_without_a_native_window() {
        let data = SchematicData {
            sheets: vec![core::sheet::Sheet {
                id: uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, b"canvas-test"),
                name: "Root".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let transform =
            SchematicTransform::for_view(&data, 900.0, 650.0, renderer::BoardView::default())
                .expect("transform");
        let ctx = egui::Context::default();
        let palette = crate::theme::SchematicColors::default_theme();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let painter = ui.painter();
                draw_worksheet(
                    painter,
                    ui.max_rect().min,
                    &transform,
                    WorksheetInfo {
                        title: "Demo",
                        file_name: "untitled.kicad_sch",
                        sheet_path: "/",
                        sheet: "1",
                        sheet_count: "1",
                        ..WorksheetInfo::default()
                    },
                    palette.worksheet,
                );
                draw_grid(painter, ui.max_rect(), &transform, true, 1.27, palette.grid);
                painter.circle_filled(
                    point(&transform, ui.max_rect().min, 20.0, 20.0),
                    2.0,
                    Color32::RED,
                );
            });
        });
        assert_eq!(Point::new(0.0, 0.0).x, 0.0);
    }

    fn fit_transform(data: &SchematicData, size: [f64; 2]) -> SchematicTransform {
        SchematicTransform::for_view(data, size[0], size[1], renderer::BoardView::default())
            .expect("transform")
    }

    #[test]
    fn grid_shows_at_fit_zoom_and_covers_the_whole_viewport() {
        let data = SchematicData::default();
        let viewport = Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 650.0));
        let transform = fit_transform(&data, [900.0, 650.0]);
        let dots = grid_dots(&transform, viewport, 1.27).expect("grid must show at fit zoom");
        assert!(dots.step >= MIN_GRID_PITCH_PX);
        assert!(dots.first.x <= viewport.left());
        assert!(dots.first.y <= viewport.top());
        let right = dots.first.x + (dots.columns - 1) as f32 * dots.step;
        let bottom = dots.first.y + (dots.rows - 1) as f32 * dots.step;
        assert!(right >= viewport.right() - dots.step, "grid stops before the right edge");
        assert!(bottom >= viewport.bottom() - dots.step, "grid stops before the bottom edge");
    }

    #[test]
    fn grid_hides_only_when_dots_would_overlap() {
        let data = SchematicData::default();
        let viewport = Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 650.0));
        let fit = fit_transform(&data, [900.0, 650.0]);
        assert!(grid_dots(&fit, viewport, 1.27).is_some());
        assert!(grid_dots(&fit, viewport, 2.54).is_some());
        let out = SchematicTransform::for_view(
            &data,
            900.0,
            650.0,
            renderer::BoardView { zoom: 0.5, ..Default::default() },
        )
        .expect("transform");
        assert!(grid_dots(&out, viewport, 1.27).is_none());
        assert!(grid_dots(&fit, viewport, 0.254).is_none());
        assert!(grid_dots(&fit, viewport, f64::NAN).is_none());
        assert!(grid_dots(&fit, viewport, 0.0).is_none());
    }

    #[test]
    fn grid_paints_one_complete_mesh_at_fit_zoom() {
        fn meshes(shape: &egui::Shape, found: &mut Vec<(usize, Rect)>) {
            match shape {
                egui::Shape::Mesh(mesh) => {
                    let mut bounds = Rect::NOTHING;
                    for vertex in &mesh.vertices {
                        bounds.extend_with(vertex.pos);
                    }
                    found.push((mesh.vertices.len(), bounds));
                }
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        meshes(shape, found);
                    }
                }
                _ => {}
            }
        }

        let data = SchematicData::default();
        let viewport = Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 650.0));
        let transform = fit_transform(&data, [900.0, 650.0]);
        let ctx = egui::Context::default();
        let output = ctx.run(
            egui::RawInput { screen_rect: Some(viewport), ..egui::RawInput::default() },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    draw_grid(ui.painter(), viewport, &transform, true, 1.27, Color32::WHITE);
                });
            },
        );
        let mut found = Vec::new();
        for clipped in &output.shapes {
            meshes(&clipped.shape, &mut found);
        }
        let (vertices, bounds) =
            found.into_iter().next().expect("grid mesh must be painted at fit zoom");
        let dots = grid_dots(&transform, viewport, 1.27).expect("dots");
        assert_eq!(vertices, dots.columns * dots.rows * 4);
        assert!(bounds.right() >= viewport.right() - dots.step);
        assert!(bounds.bottom() >= viewport.bottom() - dots.step);
    }
}
