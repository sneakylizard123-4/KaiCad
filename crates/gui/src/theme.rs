//! KiCad 10-inspired Studio visual theme and exact KiCad canvas colours.
//!
//! KiCad's native widget colours are supplied by wxWidgets and the operating
//! system. These egui values reproduce its compact dark chrome; the canvas
//! colours below are copied from KiCad 10's default `colors/user.json` theme.

use eframe::egui::{self, Color32, FontId, Frame, Margin, Stroke, TextStyle, Visuals};

/// Main window and dock background.
pub const WINDOW: Color32 = Color32::from_rgb(30, 30, 30);
/// Dock and properties-panel background.
pub const PANEL: Color32 = Color32::from_rgb(37, 37, 37);
/// Menu and toolbar background.
pub const TOOLBAR: Color32 = Color32::from_rgb(45, 45, 45);
/// Raised controls and text-entry background.
pub const WIDGET: Color32 = Color32::from_rgb(55, 55, 55);
/// Hovered controls.
pub const WIDGET_HOVER: Color32 = Color32::from_rgb(66, 66, 66);
/// Separator and dock outline.
pub const BORDER: Color32 = Color32::from_rgb(72, 72, 72);
/// Primary UI text.
pub const TEXT: Color32 = Color32::from_rgb(220, 220, 220);
/// Secondary labels and disabled text.
pub const TEXT_MUTED: Color32 = Color32::from_rgb(150, 150, 150);
/// Focus, active-tool and selection accent.
pub const ACCENT: Color32 = Color32::from_rgb(74, 144, 217);
/// Active-tool background.
pub const SELECTION: Color32 = Color32::from_rgb(50, 83, 117);
pub const ERROR: Color32 = Color32::from_rgb(244, 112, 112);
pub const WARNING: Color32 = Color32::from_rgb(238, 193, 92);
pub const SUCCESS: Color32 = Color32::from_rgb(111, 207, 151);

/// Exact KiCad 10 schematic canvas colours.
pub mod schematic {
    use eframe::egui::Color32;

    pub const BACKGROUND: Color32 = Color32::from_rgb(245, 244, 239);
    pub const GRID: Color32 = Color32::from_rgb(181, 181, 181);
    pub const GRID_AXES: Color32 = Color32::from_rgb(0, 0, 132);
    pub const WIRE: Color32 = Color32::from_rgb(0, 150, 0);
    pub const BUS: Color32 = Color32::from_rgb(0, 0, 132);
    pub const JUNCTION: Color32 = WIRE;
    pub const NO_CONNECT: Color32 = Color32::from_rgb(0, 0, 132);
    pub const COMPONENT_BODY: Color32 = Color32::from_rgb(255, 255, 194);
    pub const COMPONENT_OUTLINE: Color32 = Color32::from_rgb(132, 0, 0);
    pub const PIN: Color32 = COMPONENT_OUTLINE;
    pub const PIN_NAME: Color32 = Color32::from_rgb(0, 100, 100);
    pub const PIN_NUMBER: Color32 = Color32::from_rgb(169, 0, 0);
    pub const REFERENCE: Color32 = Color32::from_rgb(0, 100, 100);
    pub const VALUE: Color32 = REFERENCE;
    pub const FIELDS: Color32 = Color32::from_rgb(132, 0, 132);
    pub const LABEL_LOCAL: Color32 = Color32::from_rgb(15, 15, 15);
    pub const LABEL_GLOBAL: Color32 = Color32::from_rgb(132, 0, 0);
    pub const LABEL_HIERARCHICAL: Color32 = Color32::from_rgb(114, 86, 0);
    pub const SHEET: Color32 = Color32::from_rgb(132, 0, 0);
    pub const SHEET_NAME: Color32 = Color32::from_rgb(0, 100, 100);
    pub const SHEET_FILENAME: Color32 = Color32::from_rgb(114, 86, 0);
    pub const SHEET_LABEL: Color32 = Color32::from_rgb(0, 100, 100);
    pub const WORKSHEET: Color32 = Color32::from_rgb(132, 0, 0);
    pub const CURSOR: Color32 = Color32::from_rgb(15, 15, 15);
    pub const HIDDEN: Color32 = Color32::from_rgb(194, 194, 194);
    pub const NOTE: Color32 = Color32::from_rgb(0, 0, 194);
}

/// Exact KiCad 10 PCB canvas colours.
pub mod pcb {
    use eframe::egui::Color32;

    pub const BACKGROUND: Color32 = Color32::from_rgb(0, 16, 35);
    pub const GRID: Color32 = Color32::from_rgb(132, 132, 132);
    pub const GRID_AXES: Color32 = Color32::from_rgb(194, 194, 194);
    pub const EDGE_CUTS: Color32 = Color32::from_rgb(208, 210, 205);
    pub const WORKSHEET: Color32 = Color32::from_rgb(200, 114, 171);
    pub const F_CU: Color32 = Color32::from_rgb(200, 52, 52);
    pub const B_CU: Color32 = Color32::from_rgb(77, 127, 196);
    pub const F_SILKS: Color32 = Color32::from_rgb(242, 237, 161);
    pub const B_SILKS: Color32 = Color32::from_rgb(232, 178, 167);
    pub const F_FAB: Color32 = Color32::from_rgb(175, 175, 175);
    pub const B_FAB: Color32 = Color32::from_rgb(88, 93, 132);
    pub const COURTYARD: Color32 = Color32::from_rgb(255, 38, 226);
    pub const PAD_PLATED_HOLE: Color32 = Color32::from_rgb(194, 194, 0);
    pub const VIA_HOLE: Color32 = Color32::from_rgb(227, 183, 46);
    pub const VIA_HOLE_WALLS: Color32 = Color32::from_rgb(236, 236, 236);
    pub const CURSOR: Color32 = Color32::WHITE;

    /// KiCad's first eight inner-copper colours.
    pub const INNER_COPPER: [Color32; 8] = [
        Color32::from_rgb(127, 200, 127),
        Color32::from_rgb(206, 125, 44),
        Color32::from_rgb(79, 203, 203),
        Color32::from_rgb(219, 98, 139),
        Color32::from_rgb(167, 165, 198),
        Color32::from_rgb(40, 204, 217),
        Color32::from_rgb(232, 178, 167),
        Color32::from_rgb(242, 237, 161),
    ];

    /// Resolve the colour of a one-based copper layer index.
    #[must_use]
    pub fn copper(layer_index: usize, layer_count: usize) -> Color32 {
        if layer_index == 0 {
            F_CU
        } else if layer_index + 1 == layer_count {
            B_CU
        } else {
            INNER_COPPER[(layer_index - 1) % INNER_COPPER.len()]
        }
    }
}

/// Apply compact KiCad-like dark chrome to an egui context.
pub fn install(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.visuals = Visuals::dark();
    style.visuals.dark_mode = true;
    style.visuals.panel_fill = PANEL;
    style.visuals.window_fill = WINDOW;
    style.visuals.extreme_bg_color = Color32::from_rgb(24, 24, 24);
    style.visuals.faint_bg_color = Color32::from_rgb(42, 42, 42);
    style.visuals.code_bg_color = Color32::from_rgb(28, 28, 28);
    style.visuals.override_text_color = Some(TEXT);
    style.visuals.selection.bg_fill = SELECTION;
    style.visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    style.visuals.hyperlink_color = ACCENT;
    style.visuals.widgets.noninteractive.bg_fill = PANEL;
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    style.visuals.widgets.inactive.bg_fill = WIDGET;
    style.visuals.widgets.inactive.weak_bg_fill = WIDGET;
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    style.visuals.widgets.hovered.bg_fill = WIDGET_HOVER;
    style.visuals.widgets.hovered.weak_bg_fill = WIDGET_HOVER;
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    style.visuals.widgets.active.bg_fill = SELECTION;
    style.visuals.widgets.active.weak_bg_fill = SELECTION;
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    style.visuals.widgets.open.bg_fill = WIDGET_HOVER;
    style.visuals.widgets.open.weak_bg_fill = WIDGET_HOVER;
    style.visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
    style.visuals.menu_corner_radius = 2.0.into();
    style.visuals.window_corner_radius = 3.0.into();
    style.spacing.item_spacing = egui::vec2(4.0, 3.0);
    style.spacing.button_padding = egui::vec2(5.0, 2.0);
    style.spacing.menu_margin = Margin::same(4);
    style.spacing.window_margin = Margin::same(6);
    style.spacing.indent = 16.0;
    style.spacing.interact_size = egui::vec2(36.0, 22.0);
    style.spacing.scroll = egui::style::ScrollStyle::thin();
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(10.0)),
        (TextStyle::Body, FontId::proportional(12.0)),
        (TextStyle::Monospace, FontId::monospace(11.0)),
        (TextStyle::Button, FontId::proportional(12.0)),
        (TextStyle::Heading, FontId::proportional(15.0)),
    ]
    .into();
    ctx.set_style(style);
}

/// Frame used for the menu and icon toolbars.
pub fn toolbar_frame() -> Frame {
    Frame::new()
        .fill(TOOLBAR)
        .inner_margin(Margin::symmetric(4, 2))
        .stroke(Stroke::new(1.0_f32, BORDER))
}

/// Frame used for docked panels.
pub fn dock_frame() -> Frame {
    Frame::new().fill(PANEL).inner_margin(Margin::same(5))
}

/// Draw a KiCad-style dock heading.
pub fn dock_heading(ui: &mut egui::Ui, title: &str) {
    ui.add_space(2.0);
    ui.label(egui::RichText::new(title).strong().color(TEXT));
    ui.add_space(2.0);
    ui.separator();
}

/// Draw a dock heading with a KiCad-style close button; returns true when clicked.
pub fn dock_heading_close(ui: &mut egui::Ui, title: &str) -> bool {
    ui.add_space(2.0);
    let mut close = false;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(title).strong().color(TEXT));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            close = ui.small_button("×").on_hover_text("Close panel").clicked();
        });
    });
    ui.add_space(2.0);
    ui.separator();
    close
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inner_copper_cycles_without_touching_outer_layers() {
        assert_eq!(pcb::copper(0, 4), pcb::F_CU);
        assert_eq!(pcb::copper(3, 4), pcb::B_CU);
        assert_eq!(pcb::copper(1, 12), pcb::INNER_COPPER[0]);
        assert_eq!(pcb::copper(9, 12), pcb::INNER_COPPER[0]);
    }

    #[test]
    fn theme_installs_headlessly() {
        let ctx = egui::Context::default();
        install(&ctx);
        assert_eq!(ctx.style().visuals.panel_fill, PANEL);
        assert_eq!(ctx.style().spacing.button_padding, egui::vec2(5.0, 2.0));
    }
}
