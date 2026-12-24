//! KiCad 10.99 Project Manager launcher metadata and original bitmap assets.
//!
//! Layout and labels follow `panel_kicad_launcher.cpp` and
//! `toolbars_kicad_manager.cpp` at upstream commit `d38a98fc41`. Artwork is
//! CC-BY-SA-4.0; see `assets/launcher/NOTICE.md`.

use eframe::egui::{self, Response, TextureHandle, TextureOptions, Ui, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LauncherTool {
    Schematic,
    Symbol,
    Pcb,
    Footprint,
    Gerber,
    Calculator,
    DrawingSheet,
    ContentManager,
}

impl LauncherTool {
    pub(crate) const ALL: [Self; 8] = [
        Self::Schematic,
        Self::Symbol,
        Self::Pcb,
        Self::Footprint,
        Self::Gerber,
        Self::Calculator,
        Self::DrawingSheet,
        Self::ContentManager,
    ];

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Schematic => "Schematic Editor",
            Self::Symbol => "Symbol Editor",
            Self::Pcb => "PCB Editor",
            Self::Footprint => "Footprint Editor",
            Self::Gerber => "Gerber Viewer",
            Self::Calculator => "Calculator Tools",
            Self::DrawingSheet => "Drawing Sheet Editor",
            Self::ContentManager => "Plugin and Content Manager",
        }
    }

    pub(crate) fn description(self) -> &'static str {
        match self {
            Self::Schematic => "Edit the project schematic",
            Self::Symbol => "Edit global and/or project schematic symbol libraries",
            Self::Pcb => "Edit the project PCB design",
            Self::Footprint => "Edit global and/or project PCB footprint libraries",
            Self::Gerber => "Preview Gerber files",
            Self::Calculator => "Show tools for calculating resistance, current capacity, etc.",
            Self::DrawingSheet => {
                "Edit drawing sheet borders and title blocks for use in schematics and PCB designs"
            }
            Self::ContentManager => {
                "Manage downloadable packages from KiCad and 3rd party repositories"
            }
        }
    }

    pub(crate) fn shortcut(self) -> Option<&'static str> {
        match self {
            Self::Schematic => Some("Ctrl+E"),
            Self::Symbol => Some("Ctrl+L"),
            Self::Pcb => Some("Ctrl+P"),
            Self::Footprint => Some("Ctrl+F"),
            Self::Gerber => Some("Ctrl+G"),
            Self::Calculator => None,
            Self::DrawingSheet => Some("Ctrl+Y"),
            Self::ContentManager => Some("Ctrl+M"),
        }
    }

    pub(crate) fn available(self) -> bool {
        matches!(self, Self::Schematic | Self::Pcb)
    }

    pub(crate) fn tooltip(self) -> String {
        let shortcut = self.shortcut().map(|key| format!(" [{key}]")).unwrap_or_default();
        let unavailable = if self.available() { "" } else { "\nNot implemented in KaiCad" };
        format!("{}{shortcut}\n{}{unavailable}", self.title(), self.description())
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|candidate| *candidate == self).expect("tool is in ALL")
    }
}

pub(crate) struct LauncherAssets {
    pub(crate) new_project: TextureHandle,
    pub(crate) open_project: TextureHandle,
    pub(crate) archive: TextureHandle,
    pub(crate) unarchive: TextureHandle,
    pub(crate) redraw: TextureHandle,
    pub(crate) browse: TextureHandle,
    pub(crate) recent: TextureHandle,
    editors: [TextureHandle; 8],
}

impl LauncherAssets {
    pub(crate) fn load(ctx: &egui::Context) -> Self {
        Self {
            new_project: texture(
                ctx,
                "new_project_from_template",
                include_bytes!("../assets/launcher/new_project_from_template_dark_24.png"),
            ),
            open_project: texture(
                ctx,
                "open_project",
                include_bytes!("../assets/launcher/open_project_dark_24.png"),
            ),
            archive: texture(ctx, "zip", include_bytes!("../assets/launcher/zip_dark_24.png")),
            unarchive: texture(
                ctx,
                "unzip",
                include_bytes!("../assets/launcher/unzip_dark_24.png"),
            ),
            redraw: texture(
                ctx,
                "refresh",
                include_bytes!("../assets/launcher/refresh_dark_24.png"),
            ),
            browse: texture(
                ctx,
                "directory_browser",
                include_bytes!("../assets/launcher/directory_browser_dark_24.png"),
            ),
            recent: texture(ctx, "recent", include_bytes!("../assets/launcher/recent_dark_24.png")),
            editors: [
                texture(
                    ctx,
                    "icon_eeschema",
                    include_bytes!("../assets/launcher/icon_eeschema_dark_48.png"),
                ),
                texture(
                    ctx,
                    "icon_libedit",
                    include_bytes!("../assets/launcher/icon_libedit_dark_48.png"),
                ),
                texture(
                    ctx,
                    "icon_pcbnew",
                    include_bytes!("../assets/launcher/icon_pcbnew_dark_48.png"),
                ),
                texture(
                    ctx,
                    "icon_modedit",
                    include_bytes!("../assets/launcher/icon_modedit_dark_48.png"),
                ),
                texture(
                    ctx,
                    "icon_gerbview",
                    include_bytes!("../assets/launcher/icon_gerbview_dark_48.png"),
                ),
                texture(
                    ctx,
                    "icon_pcbcalculator",
                    include_bytes!("../assets/launcher/icon_pcbcalculator_dark_48.png"),
                ),
                texture(
                    ctx,
                    "icon_pagelayout_editor",
                    include_bytes!("../assets/launcher/icon_pagelayout_editor_dark_48.png"),
                ),
                texture(ctx, "icon_pcm", include_bytes!("../assets/launcher/icon_pcm_dark_48.png")),
            ],
        }
    }

    pub(crate) fn editor(&self, tool: LauncherTool) -> &TextureHandle {
        &self.editors[tool.index()]
    }
}

fn texture(ctx: &egui::Context, name: &str, bytes: &[u8]) -> TextureHandle {
    let decoded = image::load_from_memory(bytes)
        .unwrap_or_else(|error| panic!("embedded launcher asset {name} is invalid: {error}"))
        .to_rgba8();
    let size = [decoded.width() as usize, decoded.height() as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, decoded.as_raw());
    ctx.load_texture(format!("kicad-launcher-{name}"), image, TextureOptions::LINEAR)
}

pub(crate) fn bitmap_button(
    ui: &mut Ui,
    texture: &TextureHandle,
    size: f32,
    tooltip: impl Into<String>,
    enabled: bool,
) -> Response {
    let padding = ui.spacing().button_padding;
    ui.spacing_mut().button_padding = Vec2::splat(4.0);
    let response = ui.add_enabled(
        enabled,
        egui::ImageButton::new((texture.id(), Vec2::splat(size))).frame(true),
    );
    ui.spacing_mut().button_padding = padding;
    response.on_hover_text(tooltip.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_rows_match_kicad_order_and_text() {
        let rows: Vec<_> =
            LauncherTool::ALL.iter().map(|tool| (tool.title(), tool.description())).collect();
        assert_eq!(rows.len(), 8);
        assert_eq!(rows[0].0, "Schematic Editor");
        assert_eq!(rows[1].0, "Symbol Editor");
        assert_eq!(rows[2].0, "PCB Editor");
        assert_eq!(rows[7].0, "Plugin and Content Manager");
        assert_eq!(rows[0].1, "Edit the project schematic");
        assert_eq!(rows[2].1, "Edit the project PCB design");
        assert_eq!(LauncherTool::Pcb.shortcut(), Some("Ctrl+P"));
        assert!(LauncherTool::Schematic.available());
        assert!(LauncherTool::Pcb.available());
        assert!(!LauncherTool::Symbol.available());
    }

    #[test]
    fn original_assets_decode_and_render_headlessly() {
        let context = egui::Context::default();
        let _ = context.run(egui::RawInput::default(), |ctx| {
            let assets = LauncherAssets::load(ctx);
            egui::CentralPanel::default().show(ctx, |ui| {
                assert_eq!(assets.new_project.size(), [24, 24]);
                assert_eq!(assets.editor(LauncherTool::Schematic).size(), [48, 48]);
                let response = bitmap_button(ui, &assets.open_project, 24.0, "Open Project", true);
                assert_eq!(response.rect.size(), Vec2::splat(32.0));
                let response = bitmap_button(
                    ui,
                    assets.editor(LauncherTool::Pcb),
                    48.0,
                    LauncherTool::Pcb.tooltip(),
                    true,
                );
                assert_eq!(response.rect.size(), Vec2::splat(56.0));
            });
        });
    }
}
