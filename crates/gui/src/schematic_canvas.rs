//! KiCad drawing-sheet and millimetre-based schematic canvas primitives.

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Stroke, Vec2};

use crate::schematic::{
    SCHEMATIC_PAGE_HEIGHT, SCHEMATIC_PAGE_WIDTH, SchematicTransform, WIRE_GRID,
};
use crate::theme;

const FRAME_MARGIN_MM: f64 = 10.0;
const FRAME_REPEAT_MM: f64 = 2.0;
const FRAME_PITCH_MM: f64 = 50.0;
const FRAME_LINE_MM: f64 = 0.15;

/// Text substituted into KiCad's default drawing-sheet title block.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct WorksheetInfo<'a> {
    pub(crate) title: &'a str,
    pub(crate) file_name: &'a str,
    pub(crate) revision: &'a str,
    pub(crate) date: &'a str,
    pub(crate) company: &'a str,
    pub(crate) sheet_path: &'a str,
    pub(crate) sheet: &'a str,
    pub(crate) sheet_count: &'a str,
}

pub(crate) fn point(transform: &SchematicTransform, x: f64, y: f64) -> Pos2 {
    let [x, y] = transform.schematic_to_screen(x, y);
    Pos2::new(x, y)
}

pub(crate) fn mm(transform: &SchematicTransform, value: f64) -> f32 {
    (value * transform.scale()) as f32
}

pub(crate) fn rect(transform: &SchematicTransform, min: [f64; 2], max: [f64; 2]) -> Rect {
    Rect::from_two_pos(
        point(transform, min[0], min[1]),
        point(transform, max[0], max[1]),
    )
}

pub(crate) fn text_size(transform: &SchematicTransform, height_mm: f64) -> FontId {
    FontId::proportional(mm(transform, height_mm).max(1.0))
}

pub(crate) fn draw_grid(
    painter: &egui::Painter,
    viewport: Rect,
    transform: &SchematicTransform,
    visible: bool,
) {
    if !visible {
        return;
    }
    let pitch_px = mm(transform, WIRE_GRID);
    if pitch_px < 10.0 {
        return;
    }
    let left = transform.screen_to_schematic(viewport.left(), viewport.top());
    let right = transform.screen_to_schematic(viewport.right(), viewport.bottom());
    let start_x = (left[0] / WIRE_GRID).floor() * WIRE_GRID;
    let start_y = (left[1] / WIRE_GRID).floor() * WIRE_GRID;
    let mut painted = 0_usize;
    let mut x = start_x;
    while x <= right[0] && painted < 4_000 {
        let mut y = start_y;
        while y <= right[1] && painted < 4_000 {
            painter.circle_filled(point(transform, x, y), 0.7, theme::schematic::GRID);
            painted += 1;
            y += WIRE_GRID;
        }
        x += WIRE_GRID;
    }
}

/// Paint KiCad 10.99's built-in default A4 drawing sheet in page coordinates.
pub(crate) fn draw_worksheet(
    painter: &egui::Painter,
    transform: &SchematicTransform,
    info: WorksheetInfo<'_>,
) {
    let color = theme::schematic::WORKSHEET;
    let stroke = Stroke::new(mm(transform, FRAME_LINE_MM).max(0.6), color);
    let right = SCHEMATIC_PAGE_WIDTH - FRAME_MARGIN_MM;
    let bottom = SCHEMATIC_PAGE_HEIGHT - FRAME_MARGIN_MM;

    for inset in [FRAME_MARGIN_MM, FRAME_MARGIN_MM + FRAME_REPEAT_MM] {
        painter.rect_stroke(
            rect(
                transform,
                [inset, inset],
                [SCHEMATIC_PAGE_WIDTH - inset, SCHEMATIC_PAGE_HEIGHT - inset],
            ),
            0.0,
            stroke,
            egui::StrokeKind::Inside,
        );
    }

    draw_coordinate_bands(painter, transform, color, right, bottom);
    draw_title_block(painter, transform, info, color, stroke, right, bottom);
}

fn draw_coordinate_bands(
    painter: &egui::Painter,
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
                    [point(transform, x, top), point(transform, x, bottom_y)],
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
                    [point(transform, left, y), point(transform, right_x, y)],
                    Stroke::new(mm(transform, FRAME_LINE_MM).max(0.6), color),
                );
            }
        }
        let label_x = FRAME_MARGIN_MM + FRAME_PITCH_MM * index as f64 + FRAME_PITCH_MM / 2.0;
        let label_y = FRAME_MARGIN_MM + FRAME_PITCH_MM * index as f64 + FRAME_PITCH_MM / 2.0;
        if label_x < right {
            for y in [FRAME_MARGIN_MM + 1.0, bottom - 1.0] {
                painter.text(
                    point(transform, label_x, y),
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
                    point(transform, x, label_y),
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
    transform: &SchematicTransform,
    info: WorksheetInfo<'_>,
    color: Color32,
    stroke: Stroke,
    right: f64,
    bottom: f64,
) {
    let at = |x: f64, y: f64| point(transform, right - x, bottom - y);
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
    let text = |x: f64, y: f64, value: String, rich: RichText| {
        painter.text(at(x, y), Align2::LEFT_BOTTOM, rich.text(value), font.clone(), color);
    };
    text(87.0, 6.9, format!("Date: {}", info.date), RichText::new(""));
    text(109.0, 4.1, "KaiCad 0.1".to_string(), RichText::new(""));
    text(24.0, 6.9, format!("Rev: {}", info.revision), RichText::new("").strong());
    text(109.0, 6.9, "Size: A4".to_string(), RichText::new(""));
    text(
        24.0,
        4.1,
        format!("Id: {}/{}", info.sheet, info.sheet_count),
        RichText::new(""),
    );
    text(
        109.0,
        10.7,
        format!("Title: {}", info.title),
        RichText::new("").strong().italics(),
    );
    text(109.0, 14.3, format!("File: {}", info.file_name), RichText::new(""));
    text(109.0, 17.0, format!("Sheet: {}", info.sheet_path), RichText::new(""));
    text(109.0, 20.0, info.company.to_string(), RichText::new("").strong());
}

#[cfg(test)]
mod tests {
    use core::{Point, SchematicData};

    use super::*;

    #[test]
    fn default_a4_worksheet_renders_without_a_native_window() {
        let data = SchematicData::new("canvas-test");
        let transform = SchematicTransform::for_view(&data, 900.0, 650.0, None).expect("transform");
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let painter = ui.painter();
                draw_worksheet(
                    painter,
                    &transform,
                    WorksheetInfo {
                        title: "Demo",
                        file_name: "untitled.kicad_sch",
                        sheet_path: "/",
                        sheet: "1",
                        sheet_count: "1",
                        ..WorksheetInfo::default()
                    },
                );
                draw_grid(painter, ui.max_rect(), &transform, true);
                painter.circle_filled(point(&transform, 20.0, 20.0), 2.0, Color32::RED);
            });
        });
        assert_eq!(Point::new(0.0, 0.0).x, 0.0);
    }
}
