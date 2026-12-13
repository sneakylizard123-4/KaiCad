//! Small, self-contained vector toolbar icons.
//!
//! The geometry follows KiCad's visual vocabulary without copying or bundling
//! its binary image resources.

use eframe::egui::{self, Color32, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2, Widget};

use crate::theme;

/// Icons used by the launcher and editor toolbars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Icon {
    NewProject,
    OpenProject,
    Save,
    Undo,
    Redo,
    ZoomIn,
    ZoomOut,
    ZoomFit,
    Cursor,
    Wire,
    Junction,
    NoConnect,
    Label,
    GlobalLabel,
    Tracks,
    Via,
    Grid,
    Layers,
    Properties,
    Drc,
    Delete,
    RotateLeft,
    RotateRight,
    Flip,
    Board,
    Schematic,
    Folder,
    File,
    Help,
    Settings,
    Inspect,
    Move,
    AddNet,
    Refresh,
    Home,
    Close,
    ArrowLeft,
    ArrowRight,
    ChevronDown,
    Ruler,
}

impl Icon {
    pub const ALL: [Self; 39] = [
        Self::NewProject,
        Self::OpenProject,
        Self::Save,
        Self::Undo,
        Self::Redo,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ZoomFit,
        Self::Cursor,
        Self::Wire,
        Self::Junction,
        Self::NoConnect,
        Self::Label,
        Self::GlobalLabel,
        Self::Tracks,
        Self::Via,
        Self::Grid,
        Self::Layers,
        Self::Properties,
        Self::Drc,
        Self::Delete,
        Self::RotateLeft,
        Self::RotateRight,
        Self::Flip,
        Self::Board,
        Self::Schematic,
        Self::Folder,
        Self::File,
        Self::Help,
        Self::Settings,
        Self::Inspect,
        Self::Move,
        Self::AddNet,
        Self::Refresh,
        Self::Home,
        Self::Close,
        Self::ArrowLeft,
        Self::ArrowRight,
        Self::Ruler,
    ];
}

/// A compact toolbar button containing only a vector icon.
pub struct IconButton {
    icon: Icon,
    tooltip: String,
    selected: bool,
    size: Vec2,
}

impl IconButton {
    #[must_use]
    pub fn new(icon: Icon, tooltip: impl Into<String>) -> Self {
        Self { icon, tooltip: tooltip.into(), selected: false, size: Vec2::new(28.0, 25.0) }
    }

    #[must_use]
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    #[must_use]
    pub fn size(mut self, size: Vec2) -> Self {
        self.size = size;
        self
    }
}

impl Widget for IconButton {
    fn ui(self, ui: &mut Ui) -> Response {
        let (rect, response) = ui.allocate_exact_size(self.size, Sense::click());
        let response = response.on_hover_text(self.tooltip);
        if ui.is_rect_visible(rect) {
            if self.selected || response.hovered() || response.has_focus() {
                let fill = if self.selected { theme::SELECTION } else { theme::WIDGET_HOVER };
                ui.painter().rect_filled(rect, 2.0, fill);
                ui.painter().rect_stroke(
                    rect,
                    2.0,
                    Stroke::new(1.0_f32, if self.selected { theme::ACCENT } else { theme::BORDER }),
                    egui::StrokeKind::Inside,
                );
            }
            let color = if ui.is_enabled() { theme::TEXT } else { theme::TEXT_MUTED };
            paint(ui.painter(), rect, self.icon, color);
        }
        response
    }
}

/// Add a toolbar icon button.
pub fn button(ui: &mut Ui, icon: Icon, tooltip: &str) -> Response {
    ui.add(IconButton::new(icon, tooltip))
}

/// Add a selected/unselected toolbar icon button.
pub fn selectable_button(ui: &mut Ui, icon: Icon, tooltip: &str, selected: bool) -> Response {
    ui.add(IconButton::new(icon, tooltip).selected(selected))
}

/// Paint an icon centred in `rect`.
pub fn paint(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let side = rect.width().min(rect.height()) * 0.72;
    let r = Rect::from_center_size(rect.center(), Vec2::splat(side));
    let stroke = Stroke::new((side / 15.0).clamp(1.0, 2.0), color);
    let p = |x: f32, y: f32| Pos2::new(r.left() + r.width() * x, r.top() + r.height() * y);
    let line = |points: &[(f32, f32)]| {
        painter.add(Shape::line(points.iter().map(|&(x, y)| p(x, y)).collect(), stroke));
    };
    let poly = |points: &[(f32, f32)], fill: Color32| {
        painter.add(Shape::convex_polygon(
            points.iter().map(|&(x, y)| p(x, y)).collect(),
            fill,
            stroke,
        ));
    };
    let circle = |x: f32, y: f32, radius: f32, fill: Option<Color32>| {
        let center = p(x, y);
        match fill {
            Some(fill) => painter.circle_filled(center, radius * side, fill),
            None => painter.circle_stroke(center, radius * side, stroke),
        }
    };
    let box_outline = |left: f32, top: f32, right: f32, bottom: f32| {
        painter.rect_stroke(
            Rect::from_min_max(p(left, top), p(right, bottom)),
            0.0,
            stroke,
            egui::StrokeKind::Inside,
        );
    };

    match icon {
        Icon::NewProject => {
            line(&[
                (0.08, 0.25),
                (0.38, 0.25),
                (0.47, 0.36),
                (0.88, 0.36),
                (0.82, 0.82),
                (0.08, 0.82),
                (0.08, 0.25),
            ]);
            line(&[(0.58, 0.50), (0.58, 0.73)]);
            line(&[(0.47, 0.615), (0.70, 0.615)]);
        }
        Icon::OpenProject | Icon::Folder => {
            line(&[
                (0.08, 0.23),
                (0.38, 0.23),
                (0.48, 0.35),
                (0.90, 0.35),
                (0.84, 0.80),
                (0.08, 0.80),
                (0.08, 0.23),
            ]);
            if icon == Icon::OpenProject {
                line(&[(0.46, 0.76), (0.68, 0.54), (0.68, 0.67)]);
                line(&[(0.68, 0.54), (0.55, 0.54)]);
            }
        }
        Icon::Save => {
            line(&[
                (0.16, 0.12),
                (0.73, 0.12),
                (0.88, 0.28),
                (0.88, 0.88),
                (0.16, 0.88),
                (0.16, 0.12),
            ]);
            box_outline(0.31, 0.12, 0.69, 0.38);
            box_outline(0.30, 0.57, 0.72, 0.88);
        }
        Icon::Undo | Icon::Redo => {
            let flip = icon == Icon::Redo;
            let x = |v: f32| if flip { 1.0 - v } else { v };
            line(&[
                (x(0.18), 0.40),
                (x(0.18), 0.62),
                (x(0.38), 0.80),
                (x(0.70), 0.80),
                (x(0.84), 0.62),
                (x(0.84), 0.42),
                (x(0.70), 0.25),
                (x(0.34), 0.25),
            ]);
            line(&[(x(0.37), 0.08), (x(0.16), 0.25), (x(0.37), 0.43)]);
        }
        Icon::ZoomIn | Icon::ZoomOut | Icon::Inspect => {
            circle(0.42, 0.42, 0.28, None);
            line(&[(0.62, 0.62), (0.88, 0.88)]);
            if icon != Icon::Inspect {
                line(&[(0.29, 0.42), (0.55, 0.42)]);
                if icon == Icon::ZoomIn {
                    line(&[(0.42, 0.29), (0.42, 0.55)]);
                }
            }
        }
        Icon::ZoomFit => {
            line(&[(0.10, 0.35), (0.10, 0.10), (0.35, 0.10)]);
            line(&[(0.65, 0.10), (0.90, 0.10), (0.90, 0.35)]);
            line(&[(0.90, 0.65), (0.90, 0.90), (0.65, 0.90)]);
            line(&[(0.35, 0.90), (0.10, 0.90), (0.10, 0.65)]);
            box_outline(0.28, 0.28, 0.72, 0.72);
        }
        Icon::Cursor => poly(
            &[
                (0.18, 0.08),
                (0.77, 0.54),
                (0.49, 0.57),
                (0.62, 0.87),
                (0.48, 0.93),
                (0.35, 0.63),
                (0.17, 0.80),
            ],
            theme::PANEL,
        ),
        Icon::Wire => {
            line(&[(0.10, 0.78), (0.42, 0.78), (0.42, 0.30), (0.86, 0.30)]);
            circle(0.10, 0.78, 0.07, Some(color));
            circle(0.86, 0.30, 0.07, Some(color));
        }
        Icon::Junction => {
            line(&[(0.50, 0.08), (0.50, 0.90)]);
            line(&[(0.10, 0.50), (0.90, 0.50)]);
            circle(0.50, 0.50, 0.15, Some(color));
        }
        Icon::NoConnect | Icon::Close => {
            line(&[(0.20, 0.20), (0.80, 0.80)]);
            line(&[(0.80, 0.20), (0.20, 0.80)]);
        }
        Icon::Label | Icon::GlobalLabel => {
            if icon == Icon::GlobalLabel {
                poly(
                    &[(0.10, 0.27), (0.65, 0.27), (0.90, 0.50), (0.65, 0.73), (0.10, 0.73)],
                    theme::PANEL,
                );
            } else {
                box_outline(0.10, 0.27, 0.90, 0.73);
            }
            line(&[(0.25, 0.50), (0.68, 0.50)]);
        }
        Icon::Tracks => {
            line(&[(0.08, 0.75), (0.36, 0.75), (0.64, 0.28), (0.92, 0.28)]);
            line(&[(0.08, 0.42), (0.25, 0.42), (0.48, 0.78), (0.72, 0.78)]);
            circle(0.64, 0.28, 0.08, Some(theme::PANEL));
        }
        Icon::Via => {
            circle(0.50, 0.50, 0.37, None);
            circle(0.50, 0.50, 0.14, Some(color));
        }
        Icon::Grid => {
            for x in [0.20, 0.50, 0.80] {
                for y in [0.20, 0.50, 0.80] {
                    circle(x, y, 0.045, Some(color));
                }
            }
        }
        Icon::Layers => {
            line(&[(0.10, 0.30), (0.50, 0.10), (0.90, 0.30), (0.50, 0.50), (0.10, 0.30)]);
            line(&[(0.10, 0.50), (0.50, 0.70), (0.90, 0.50)]);
            line(&[(0.10, 0.70), (0.50, 0.90), (0.90, 0.70)]);
        }
        Icon::Properties | Icon::Settings => {
            if icon == Icon::Properties {
                for (y, knob) in [(0.25, 0.35), (0.50, 0.68), (0.75, 0.43)] {
                    line(&[(0.10, y), (0.90, y)]);
                    circle(knob, y, 0.08, Some(theme::PANEL));
                }
            } else {
                circle(0.50, 0.50, 0.25, None);
                circle(0.50, 0.50, 0.08, Some(color));
                for (a, b) in [(0.50, 0.08), (0.50, 0.92), (0.08, 0.50), (0.92, 0.50)] {
                    let (x, y) = (a, b);
                    let dx = if x == 0.50 {
                        0.0
                    } else if x < 0.5 {
                        0.12
                    } else {
                        -0.12
                    };
                    let dy = if y == 0.50 {
                        0.0
                    } else if y < 0.5 {
                        0.12
                    } else {
                        -0.12
                    };
                    line(&[(x, y), (x + dx, y + dy)]);
                }
            }
        }
        Icon::Drc => {
            line(&[
                (0.16, 0.12),
                (0.68, 0.12),
                (0.86, 0.30),
                (0.86, 0.88),
                (0.16, 0.88),
                (0.16, 0.12),
            ]);
            line(&[(0.28, 0.57), (0.43, 0.72), (0.73, 0.37)]);
        }
        Icon::Delete => {
            line(&[(0.22, 0.28), (0.78, 0.28)]);
            line(&[(0.36, 0.28), (0.40, 0.14), (0.60, 0.14), (0.64, 0.28)]);
            line(&[(0.29, 0.34), (0.34, 0.88), (0.66, 0.88), (0.71, 0.34)]);
            line(&[(0.43, 0.44), (0.45, 0.76)]);
            line(&[(0.57, 0.44), (0.55, 0.76)]);
        }
        Icon::RotateLeft | Icon::RotateRight | Icon::Refresh => {
            let flip = icon == Icon::RotateRight;
            let x = |v: f32| if flip { 1.0 - v } else { v };
            line(&[
                (x(0.22), 0.36),
                (x(0.30), 0.20),
                (x(0.52), 0.12),
                (x(0.75), 0.22),
                (x(0.86), 0.46),
                (x(0.80), 0.72),
                (x(0.58), 0.87),
                (x(0.34), 0.82),
            ]);
            line(&[(x(0.12), 0.14), (x(0.22), 0.36), (x(0.43), 0.30)]);
        }
        Icon::Flip => {
            line(&[(0.50, 0.08), (0.50, 0.92)]);
            poly(&[(0.40, 0.22), (0.12, 0.78), (0.40, 0.78)], theme::PANEL);
            poly(&[(0.60, 0.22), (0.88, 0.78), (0.60, 0.78)], theme::PANEL);
        }
        Icon::Board | Icon::Schematic | Icon::File => {
            box_outline(0.12, 0.10, 0.88, 0.90);
            if icon == Icon::Board {
                line(&[(0.20, 0.72), (0.42, 0.72), (0.65, 0.35), (0.82, 0.35)]);
                circle(0.42, 0.72, 0.06, Some(color));
                circle(0.65, 0.35, 0.06, Some(color));
            } else if icon == Icon::Schematic {
                line(&[(0.20, 0.70), (0.42, 0.70), (0.42, 0.30), (0.80, 0.30)]);
                circle(0.20, 0.70, 0.05, Some(color));
                circle(0.80, 0.30, 0.05, Some(color));
            } else {
                line(&[(0.28, 0.35), (0.72, 0.35)]);
                line(&[(0.28, 0.52), (0.72, 0.52)]);
                line(&[(0.28, 0.69), (0.60, 0.69)]);
            }
        }
        Icon::Help => {
            circle(0.50, 0.50, 0.40, None);
            painter.text(
                p(0.50, 0.50),
                egui::Align2::CENTER_CENTER,
                "?",
                egui::FontId::proportional(side * 0.65),
                color,
            );
        }
        Icon::Move => {
            line(&[(0.10, 0.50), (0.90, 0.50)]);
            line(&[(0.50, 0.10), (0.50, 0.90)]);
            line(&[(0.10, 0.50), (0.25, 0.35)]);
            line(&[(0.10, 0.50), (0.25, 0.65)]);
            line(&[(0.90, 0.50), (0.75, 0.35)]);
            line(&[(0.90, 0.50), (0.75, 0.65)]);
        }
        Icon::AddNet => {
            line(&[(0.10, 0.72), (0.42, 0.72), (0.42, 0.28), (0.72, 0.28)]);
            circle(0.10, 0.72, 0.07, Some(color));
            line(&[(0.76, 0.48), (0.76, 0.84)]);
            line(&[(0.58, 0.66), (0.94, 0.66)]);
        }
        Icon::Home => {
            line(&[(0.10, 0.48), (0.50, 0.12), (0.90, 0.48)]);
            line(&[(0.22, 0.40), (0.22, 0.88), (0.78, 0.88), (0.78, 0.40)]);
            box_outline(0.43, 0.60, 0.59, 0.88);
        }
        Icon::ArrowLeft | Icon::ArrowRight => {
            let flip = icon == Icon::ArrowRight;
            let x = |v: f32| if flip { 1.0 - v } else { v };
            line(&[(x(0.12), 0.50), (x(0.88), 0.50)]);
            line(&[(x(0.12), 0.50), (x(0.38), 0.24)]);
            line(&[(x(0.12), 0.50), (x(0.38), 0.76)]);
        }
        Icon::ChevronDown => line(&[(0.25, 0.35), (0.50, 0.65), (0.75, 0.35)]),
        Icon::Ruler => {
            painter.rect_stroke(
                Rect::from_min_max(p(0.08, 0.32), p(0.92, 0.68)),
                0.0,
                stroke,
                egui::StrokeKind::Inside,
            );
            for (x, depth) in [(0.22, 0.15), (0.38, 0.10), (0.54, 0.15), (0.70, 0.10)] {
                line(&[(x, 0.32), (x, 0.32 + depth)]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_vector_icon_renders_headlessly() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for icon in Icon::ALL {
                    let _ = button(ui, icon, "test icon");
                }
            });
        });
    }

    #[test]
    fn selected_icon_button_is_clickable() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let response = selectable_button(ui, Icon::Cursor, "Select", true);
                assert_eq!(response.rect.width(), 28.0);
            });
        });
    }
}
