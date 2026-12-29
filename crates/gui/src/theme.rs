//! KiCad 10-inspired Studio visual theme and exact KiCad canvas colours.
//!
//! KiCad's native widget colours are supplied by wxWidgets and the operating
//! system. These egui values reproduce its compact dark chrome; the canvas
//! colours below are copied from KiCad 10's default `colors/user.json` theme.

use std::path::{Path, PathBuf};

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

/// Identifier of the built-in default schematic color theme.
pub const DEFAULT_SCHEMATIC_THEME_ID: &str = "_builtin_default";
/// Identifier of the built-in KiCad classic schematic color theme.
pub const CLASSIC_SCHEMATIC_THEME_ID: &str = "_builtin_classic";

/// Color slots shown in the schematic color theme editor.
///
/// The keys match KiCad color theme JSON `schematic` keys.
pub const SCHEMATIC_COLOR_SLOTS: [(&str, &str); 37] = [
    ("background", "Background"),
    ("grid", "Grid"),
    ("grid_axes", "Grid axes"),
    ("wire", "Wire"),
    ("bus", "Bus"),
    ("bus_junction", "Bus junction"),
    ("junction", "Junction"),
    ("no_connect", "No-connect"),
    ("component_body", "Symbol body fill"),
    ("component_outline", "Symbol outline"),
    ("pin", "Pin"),
    ("pin_name", "Pin name"),
    ("pin_number", "Pin number"),
    ("reference", "Reference"),
    ("value", "Value"),
    ("fields", "Fields"),
    ("label_local", "Local label"),
    ("label_global", "Global and power label"),
    ("label_hier", "Hierarchical label"),
    ("sheet", "Sheet border"),
    ("sheet_fields", "Sheet fields"),
    ("sheet_name", "Sheet name"),
    ("sheet_filename", "Sheet filename"),
    ("sheet_label", "Sheet pin"),
    ("worksheet", "Drawing sheet"),
    ("hidden", "Hidden items"),
    ("note", "Graphic note"),
    ("note_background", "Note fill"),
    ("cursor", "Cursor"),
    ("anchor", "Anchor"),
    ("aux_items", "Auxiliary items"),
    ("page_limits", "Page limits"),
    ("erc_error", "ERC error"),
    ("erc_warning", "ERC warning"),
    ("rule_area", "Rule area"),
    ("netclass_flag", "Net class directive"),
    ("sheet_background", "Sheet fill"),
];

/// Colors used to draw a schematic canvas.
///
/// The defaults match KiCad 10's built-in `KiCad Default` theme. Installed
/// KiCad color themes can replace any slot; missing or invalid slots keep the
/// default color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchematicColors {
    pub background: Color32,
    pub grid: Color32,
    pub grid_axes: Color32,
    pub wire: Color32,
    pub bus: Color32,
    pub bus_junction: Color32,
    pub junction: Color32,
    pub no_connect: Color32,
    pub component_body: Color32,
    pub component_outline: Color32,
    pub pin: Color32,
    pub pin_name: Color32,
    pub pin_number: Color32,
    pub reference: Color32,
    pub value: Color32,
    pub fields: Color32,
    pub label_local: Color32,
    pub label_global: Color32,
    pub label_hier: Color32,
    pub sheet: Color32,
    pub sheet_fields: Color32,
    pub sheet_name: Color32,
    pub sheet_filename: Color32,
    pub sheet_label: Color32,
    pub worksheet: Color32,
    pub hidden: Color32,
    pub note: Color32,
    pub note_background: Color32,
    pub cursor: Color32,
    pub anchor: Color32,
    pub aux_items: Color32,
    pub page_limits: Color32,
    pub erc_error: Color32,
    pub erc_warning: Color32,
    pub rule_area: Color32,
    pub netclass_flag: Color32,
    pub sheet_background: Color32,
}

impl Default for SchematicColors {
    fn default() -> Self {
        Self::default_theme()
    }
}

impl SchematicColors {
    /// KiCad's built-in default schematic palette (`KiCad Default`).
    #[must_use]
    pub fn default_theme() -> Self {
        Self {
            background: schematic::BACKGROUND,
            grid: schematic::GRID,
            grid_axes: schematic::GRID_AXES,
            wire: schematic::WIRE,
            bus: schematic::BUS,
            bus_junction: schematic::BUS,
            junction: schematic::JUNCTION,
            no_connect: schematic::NO_CONNECT,
            component_body: schematic::COMPONENT_BODY,
            component_outline: schematic::COMPONENT_OUTLINE,
            pin: schematic::PIN,
            pin_name: schematic::PIN_NAME,
            pin_number: schematic::PIN_NUMBER,
            reference: schematic::REFERENCE,
            value: schematic::VALUE,
            fields: schematic::FIELDS,
            label_local: schematic::LABEL_LOCAL,
            label_global: schematic::LABEL_GLOBAL,
            label_hier: schematic::LABEL_HIERARCHICAL,
            sheet: schematic::SHEET,
            sheet_fields: schematic::FIELDS,
            sheet_name: schematic::SHEET_NAME,
            sheet_filename: schematic::SHEET_FILENAME,
            sheet_label: schematic::SHEET_LABEL,
            worksheet: schematic::WORKSHEET,
            hidden: schematic::HIDDEN,
            note: schematic::NOTE,
            note_background: Color32::from_rgba_unmultiplied(0, 0, 0, 0),
            cursor: schematic::CURSOR,
            anchor: Color32::from_rgb(0, 0, 255),
            aux_items: Color32::from_rgb(0, 0, 0),
            page_limits: schematic::GRID,
            erc_error: Color32::from_rgba_unmultiplied(230, 9, 13, 204),
            erc_warning: Color32::from_rgba_unmultiplied(209, 146, 0, 204),
            rule_area: Color32::from_rgb(255, 0, 0),
            netclass_flag: Color32::from_rgb(72, 72, 72),
            sheet_background: Color32::from_rgba_unmultiplied(255, 255, 255, 0),
        }
    }

    /// KiCad's built-in classic schematic palette (`KiCad Classic`).
    ///
    /// Values follow KiCad's legacy named colors, where `RED` is `(0, 0, 132)`
    /// and `BLUE` is `(132, 0, 0)`.
    #[must_use]
    pub fn classic() -> Self {
        let red = Color32::from_rgb(0, 0, 132);
        let blue = Color32::from_rgb(132, 0, 0);
        let green = Color32::from_rgb(0, 132, 0);
        let cyan = Color32::from_rgb(132, 132, 0);
        let magenta = Color32::from_rgb(132, 0, 132);
        let brown = Color32::from_rgb(0, 132, 132);
        let dark_gray = Color32::from_rgb(132, 132, 132);
        let light_gray = Color32::from_rgb(194, 194, 194);
        Self {
            background: Color32::from_rgb(255, 255, 255),
            grid: dark_gray,
            grid_axes: blue,
            wire: green,
            bus: blue,
            bus_junction: blue,
            junction: green,
            no_connect: blue,
            component_body: Color32::from_rgb(194, 255, 255),
            component_outline: red,
            pin: red,
            pin_name: cyan,
            pin_number: red,
            reference: cyan,
            value: cyan,
            fields: magenta,
            label_local: Color32::from_rgb(0, 0, 0),
            label_global: red,
            label_hier: brown,
            sheet: magenta,
            sheet_fields: magenta,
            sheet_name: cyan,
            sheet_filename: brown,
            sheet_label: cyan,
            worksheet: red,
            hidden: light_gray,
            note: Color32::from_rgb(194, 0, 0),
            note_background: Color32::from_rgba_unmultiplied(0, 0, 0, 0),
            cursor: Color32::from_rgb(0, 0, 0),
            anchor: Color32::from_rgb(0, 0, 255),
            aux_items: Color32::from_rgb(0, 0, 0),
            page_limits: dark_gray,
            erc_error: Color32::from_rgba_unmultiplied(255, 0, 0, 204),
            erc_warning: Color32::from_rgba_unmultiplied(0, 255, 0, 204),
            rule_area: red,
            netclass_flag: Color32::from_rgb(0, 0, 0),
            sheet_background: Color32::from_rgba_unmultiplied(255, 255, 255, 0),
        }
    }

    /// Read one palette slot by its KiCad color theme key.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<Color32> {
        Some(match key {
            "background" => self.background,
            "grid" => self.grid,
            "grid_axes" => self.grid_axes,
            "wire" => self.wire,
            "bus" => self.bus,
            "bus_junction" => self.bus_junction,
            "junction" => self.junction,
            "no_connect" => self.no_connect,
            "component_body" => self.component_body,
            "component_outline" => self.component_outline,
            "pin" => self.pin,
            "pin_name" => self.pin_name,
            "pin_number" => self.pin_number,
            "reference" => self.reference,
            "value" => self.value,
            "fields" => self.fields,
            "label_local" => self.label_local,
            "label_global" => self.label_global,
            "label_hier" => self.label_hier,
            "sheet" => self.sheet,
            "sheet_fields" => self.sheet_fields,
            "sheet_name" => self.sheet_name,
            "sheet_filename" => self.sheet_filename,
            "sheet_label" => self.sheet_label,
            "worksheet" => self.worksheet,
            "hidden" => self.hidden,
            "note" => self.note,
            "note_background" => self.note_background,
            "cursor" => self.cursor,
            "anchor" => self.anchor,
            "aux_items" => self.aux_items,
            "page_limits" => self.page_limits,
            "erc_error" => self.erc_error,
            "erc_warning" => self.erc_warning,
            "rule_area" => self.rule_area,
            "netclass_flag" => self.netclass_flag,
            "sheet_background" => self.sheet_background,
            _ => return None,
        })
    }

    /// Set one palette slot by its KiCad color theme key. Returns false for an unknown key.
    pub fn set(&mut self, key: &str, color: Color32) -> bool {
        let slot = match key {
            "background" => &mut self.background,
            "grid" => &mut self.grid,
            "grid_axes" => &mut self.grid_axes,
            "wire" => &mut self.wire,
            "bus" => &mut self.bus,
            "bus_junction" => &mut self.bus_junction,
            "junction" => &mut self.junction,
            "no_connect" => &mut self.no_connect,
            "component_body" => &mut self.component_body,
            "component_outline" => &mut self.component_outline,
            "pin" => &mut self.pin,
            "pin_name" => &mut self.pin_name,
            "pin_number" => &mut self.pin_number,
            "reference" => &mut self.reference,
            "value" => &mut self.value,
            "fields" => &mut self.fields,
            "label_local" => &mut self.label_local,
            "label_global" => &mut self.label_global,
            "label_hier" => &mut self.label_hier,
            "sheet" => &mut self.sheet,
            "sheet_fields" => &mut self.sheet_fields,
            "sheet_name" => &mut self.sheet_name,
            "sheet_filename" => &mut self.sheet_filename,
            "sheet_label" => &mut self.sheet_label,
            "worksheet" => &mut self.worksheet,
            "hidden" => &mut self.hidden,
            "note" => &mut self.note,
            "note_background" => &mut self.note_background,
            "cursor" => &mut self.cursor,
            "anchor" => &mut self.anchor,
            "aux_items" => &mut self.aux_items,
            "page_limits" => &mut self.page_limits,
            "erc_error" => &mut self.erc_error,
            "erc_warning" => &mut self.erc_warning,
            "rule_area" => &mut self.rule_area,
            "netclass_flag" => &mut self.netclass_flag,
            "sheet_background" => &mut self.sheet_background,
            _ => return false,
        };
        *slot = color;
        true
    }
}

/// One selectable schematic color theme.
#[derive(Debug, Clone)]
pub struct SchematicTheme {
    /// Stable identifier: a built-in id or the theme JSON file path.
    pub id: String,
    /// Display name from `meta.name` or the file stem.
    pub name: String,
    /// Palette applied to the schematic canvas.
    pub colors: SchematicColors,
    /// JSON file for file-backed themes.
    pub source_path: Option<PathBuf>,
    /// Whether KaiCad must not overwrite the theme file.
    pub read_only: bool,
}

impl SchematicTheme {
    /// Whether changes can be saved back to this theme's file.
    #[must_use]
    pub fn is_editable(&self) -> bool {
        !self.read_only && self.source_path.is_some()
    }
}

/// Built-in KiCad Default and KiCad Classic schematic themes.
#[must_use]
pub fn builtin_schematic_themes() -> Vec<SchematicTheme> {
    vec![
        SchematicTheme {
            id: DEFAULT_SCHEMATIC_THEME_ID.to_string(),
            name: "KiCad Default".to_string(),
            colors: SchematicColors::default_theme(),
            source_path: None,
            read_only: true,
        },
        SchematicTheme {
            id: CLASSIC_SCHEMATIC_THEME_ID.to_string(),
            name: "KiCad Classic".to_string(),
            colors: SchematicColors::classic(),
            source_path: None,
            read_only: true,
        },
    ]
}

/// KaiCad user color theme directory (`~/.config/kaicad/colors`).
#[must_use]
pub fn kaicad_colors_dir() -> Option<PathBuf> {
    config_home().map(|dir| dir.join("kaicad/colors"))
}

/// Find built-in, installed KiCad and KaiCad user schematic color themes.
#[must_use]
pub fn discover_schematic_themes() -> Vec<SchematicTheme> {
    let user_dir = kaicad_colors_dir();
    discover_schematic_themes_with_user_dir(user_dir.as_deref())
}

/// Find schematic color themes using an explicit KaiCad user theme directory.
#[must_use]
pub fn discover_schematic_themes_with_user_dir(user_dir: Option<&Path>) -> Vec<SchematicTheme> {
    let mut themes = builtin_schematic_themes();
    let mut seen_paths = Vec::new();
    let mut directories: Vec<(PathBuf, bool, bool)> = Vec::new();
    if let Some(dir) = user_dir {
        directories.push((dir.to_path_buf(), false, false));
    }
    if let Some(dir) = kicad_config_colors_dir() {
        directories.push((dir, false, true));
    }
    for dir in kicad_third_party_colors_dirs() {
        directories.push((dir, true, true));
    }
    for dir in system_colors_dirs() {
        directories.push((dir, false, true));
    }
    for (directory, recursive, read_only) in directories {
        let mut files = Vec::new();
        collect_theme_files(&directory, recursive, &mut files);
        files.sort();
        for path in files {
            if path.file_name().and_then(|name| name.to_str()) == Some("user.json") {
                continue;
            }
            let display = path.display().to_string();
            if seen_paths.contains(&display) {
                continue;
            }
            if let Some(theme) = parse_theme_file(&path, read_only) {
                seen_paths.push(display);
                themes.push(theme);
            }
        }
    }
    let builtin_names: Vec<String> =
        themes.iter().take(2).map(|theme| theme.name.to_lowercase()).collect();
    for theme in themes.iter_mut().skip(2) {
        if builtin_names.contains(&theme.name.to_lowercase())
            && let Some(path) = &theme.source_path
        {
            let stem = path.file_stem().and_then(|value| value.to_str()).unwrap_or("theme");
            theme.name = format!("{} ({stem})", theme.name);
        }
    }
    let mut external: Vec<SchematicTheme> = themes.split_off(2);
    external.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.id.cmp(&right.id))
    });
    themes.extend(external);
    themes
}

/// Save a new KaiCad user schematic theme under the user's config directory.
pub fn save_user_schematic_theme(name: &str, colors: &SchematicColors) -> Result<PathBuf, String> {
    let directory = kaicad_colors_dir()
        .ok_or_else(|| "Could not find a user config directory for color themes.".to_string())?;
    save_schematic_theme_in(&directory, name, colors)
}

/// Save a new KaiCad user schematic theme in `directory` without overwriting existing files.
pub fn save_schematic_theme_in(
    directory: &Path,
    name: &str,
    colors: &SchematicColors,
) -> Result<PathBuf, String> {
    let base = theme_file_slug(name);
    let mut path = directory.join(format!("{base}.json"));
    let mut suffix = 2_u32;
    while path.exists() {
        path = directory.join(format!("{base}-{suffix}.json"));
        suffix += 1;
    }
    write_schematic_theme_file(&path, name, colors)?;
    Ok(path)
}

/// Write a schematic theme JSON file in KiCad's color theme format.
pub fn write_schematic_theme_file(
    path: &Path,
    name: &str,
    colors: &SchematicColors,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, schematic_theme_json(name, colors))
        .map_err(|error| format!("Could not write {}: {error}", path.display()))
}

/// Render a schematic color theme as deterministic KiCad-compatible JSON.
#[must_use]
pub fn schematic_theme_json(name: &str, colors: &SchematicColors) -> String {
    let mut schematic = serde_json::Map::new();
    for (key, _) in SCHEMATIC_COLOR_SLOTS {
        if let Some(color) = colors.get(key) {
            schematic.insert(key.to_string(), serde_json::Value::String(css_color_string(color)));
        }
    }
    let document = serde_json::json!({
        "meta": {
            "filename": theme_file_slug(name),
            "name": name,
            "version": 5,
        },
        "schematic": serde_json::Value::Object(schematic),
    });
    let mut output = serde_json::to_string_pretty(&document).unwrap_or_default();
    output.push('\n');
    output
}

/// Parse a CSS `rgb(r, g, b)` or `rgba(r, g, b, a)` color string.
#[must_use]
pub fn parse_css_color(input: &str) -> Option<Color32> {
    let input = input.trim();
    let (body, has_alpha) = if let Some(rest) = input.strip_prefix("rgb(") {
        (rest.strip_suffix(')')?, false)
    } else {
        let rest = input.strip_prefix("rgba(")?;
        (rest.strip_suffix(')')?, true)
    };
    let parts: Vec<&str> = body.split(',').map(str::trim).collect();
    if parts.len() != if has_alpha { 4 } else { 3 } {
        return None;
    }
    let channel = |value: &str| value.parse::<i64>().ok().filter(|v| (0..=255).contains(v));
    let red = channel(parts[0])? as u8;
    let green = channel(parts[1])? as u8;
    let blue = channel(parts[2])? as u8;
    let alpha = if has_alpha {
        let value = parts[3].parse::<f64>().ok().filter(|v| v.is_finite())?;
        (value.clamp(0.0, 1.0) * 255.0).round() as u8
    } else {
        255
    };
    Some(Color32::from_rgba_unmultiplied(red, green, blue, alpha))
}

fn parse_theme_file(path: &Path, read_only: bool) -> Option<SchematicTheme> {
    let text = std::fs::read_to_string(path).ok()?;
    let document: serde_json::Value = serde_json::from_str(&text).ok()?;
    let schematic = document.get("schematic")?.as_object()?;
    let name = document
        .get("meta")
        .and_then(|meta| meta.get("name"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .or_else(|| path.file_stem().and_then(|stem| stem.to_str()).map(str::to_string))?;
    let mut colors = SchematicColors::default_theme();
    let mut recognized = false;
    for (key, raw) in schematic {
        let Some(raw) = raw.as_str() else {
            continue;
        };
        let Some(color) = parse_css_color(raw) else {
            continue;
        };
        if colors.set(key, color) {
            recognized = true;
        }
    }
    if !recognized {
        return None;
    }
    Some(SchematicTheme {
        id: path.display().to_string(),
        name,
        colors,
        source_path: Some(path.to_path_buf()),
        read_only,
    })
}

fn css_color_string(color: Color32) -> String {
    let [red, green, blue, alpha] = color.to_srgba_unmultiplied();
    if alpha == 255 {
        format!("rgb({red}, {green}, {blue})")
    } else {
        let mut ratio = format!("{:.3}", f64::from(alpha) / 255.0);
        while ratio.contains('.') && ratio.ends_with('0') {
            ratio.pop();
        }
        if ratio.ends_with('.') {
            ratio.pop();
        }
        format!("rgba({red}, {green}, {blue}, {ratio})")
    }
}

fn theme_file_slug(name: &str) -> String {
    let mut slug = String::new();
    let mut pending_dash = false;
    for character in name.trim().chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
            pending_dash = false;
        } else if !slug.is_empty() && !pending_dash {
            slug.push('-');
            pending_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() { "theme".to_string() } else { slug }
}

fn collect_theme_files(directory: &Path, recursive: bool, output: &mut Vec<PathBuf>) {
    let Ok(read_dir) = std::fs::read_dir(directory) else {
        return;
    };
    let mut entries: Vec<PathBuf> = read_dir.flatten().map(|entry| entry.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            if recursive {
                let Ok(subdir) = std::fs::read_dir(&path) else {
                    continue;
                };
                let mut files: Vec<PathBuf> = subdir
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|file| is_json_file(file))
                    .collect();
                files.sort();
                output.extend(files);
            }
        } else if is_json_file(&path) {
            output.push(path);
        }
    }
}

fn is_json_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.trim().is_empty())
}

fn home_dir() -> Option<PathBuf> {
    non_empty_env("HOME").map(PathBuf::from)
}

fn config_home() -> Option<PathBuf> {
    non_empty_env("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join(".config")))
}

fn kicad_config_colors_dir() -> Option<PathBuf> {
    let base = if let Some(value) = non_empty_env("KICAD_CONFIG_HOME") {
        PathBuf::from(value)
    } else {
        config_home()?.join("kicad")
    };
    Some(base.join("10.0/colors"))
}

fn kicad_third_party_colors_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(value) = non_empty_env("KICAD10_3RD_PARTY") {
        dirs.push(PathBuf::from(value).join("colors"));
    }
    let data_home = non_empty_env("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join(".local/share")));
    if let Some(data) = data_home {
        let dir = data.join("kicad/10.0/3rdparty/colors");
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

fn system_colors_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(value) = non_empty_env("KICAD10_STOCK_DATA") {
        dirs.push(PathBuf::from(value).join("colors"));
    }
    if let Some(value) = non_empty_env("APPDIR") {
        dirs.push(PathBuf::from(value).join("share/kicad/colors"));
    }
    for root in ["/usr/share/kicad", "/usr/local/share/kicad"] {
        let dir = PathBuf::from(root).join("colors");
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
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
    pub const B_CRTYD: Color32 = Color32::from_rgb(38, 233, 255);
    pub const MARGIN: Color32 = Color32::from_rgb(255, 38, 226);
    pub const F_MASK: Color32 = Color32::from_rgba_premultiplied(86, 40, 102, 102);
    pub const B_MASK: Color32 = Color32::from_rgba_premultiplied(1, 102, 95, 102);
    pub const F_PASTE: Color32 = Color32::from_rgba_premultiplied(162, 144, 139, 230);
    pub const B_PASTE: Color32 = Color32::from_rgba_premultiplied(0, 175, 175, 230);
    pub const F_ADHES: Color32 = Color32::from_rgb(132, 0, 132);
    pub const B_ADHES: Color32 = Color32::from_rgb(0, 0, 132);
    pub const NON_PLATED_HOLE: Color32 = Color32::from_rgb(26, 196, 210);
    pub const USER_DRAWINGS: Color32 = Color32::from_rgb(194, 194, 194);
    pub const USER_COMMENTS: Color32 = Color32::from_rgb(89, 148, 220);
    pub const USER_ECO1: Color32 = Color32::from_rgb(180, 219, 210);
    pub const USER_ECO2: Color32 = Color32::from_rgb(216, 200, 82);
    /// Default colours cycled by `User.1` through `User.45`.
    pub const USER_LAYERS: [Color32; 4] = [USER_DRAWINGS, USER_COMMENTS, USER_ECO1, USER_ECO2];
    pub const PAD_PLATED_HOLE: Color32 = Color32::from_rgb(194, 194, 0);
    pub const VIA_HOLE: Color32 = Color32::from_rgb(227, 183, 46);
    pub const VIA_HOLE_WALLS: Color32 = Color32::from_rgb(236, 236, 236);
    pub const CURSOR: Color32 = Color32::WHITE;

    /// KiCad's `copper.in1` through `copper.in9` colours.
    pub const INNER_COPPER: [Color32; 9] = [
        Color32::from_rgb(127, 200, 127),
        Color32::from_rgb(206, 125, 44),
        Color32::from_rgb(79, 203, 203),
        Color32::from_rgb(219, 98, 139),
        Color32::from_rgb(167, 165, 198),
        Color32::from_rgb(40, 204, 217),
        Color32::from_rgb(232, 178, 167),
        Color32::from_rgb(242, 237, 161),
        Color32::from_rgb(141, 203, 129),
    ];

    /// KiCad's looping palette for copper layers beyond `In9.Cu`.
    pub const COPPER_LOOP: [Color32; 7] = [
        Color32::from_rgb(237, 124, 51),
        Color32::from_rgb(91, 195, 235),
        Color32::from_rgb(247, 111, 142),
        Color32::from_rgb(167, 165, 198),
        Color32::from_rgb(40, 204, 217),
        Color32::from_rgb(232, 178, 167),
        Color32::from_rgb(242, 237, 161),
    ];

    /// Resolve the colour of a zero-based copper layer index.
    #[must_use]
    pub fn copper(layer_index: usize, layer_count: usize) -> Color32 {
        if layer_index == 0 {
            F_CU
        } else if layer_index + 1 == layer_count {
            B_CU
        } else {
            inner(layer_index)
        }
    }

    /// Resolve the colour of a one-based inner copper layer number.
    #[must_use]
    pub fn inner(index: usize) -> Color32 {
        if (1..=INNER_COPPER.len()).contains(&index) {
            INNER_COPPER[index - 1]
        } else {
            COPPER_LOOP[(index - INNER_COPPER.len() - 1) % COPPER_LOOP.len()]
        }
    }

    /// Resolve a KiCad default colour for a non-copper board layer.
    #[must_use]
    pub fn layer(name: &str) -> Color32 {
        match name {
            "F.SilkS" | "F.Silkscreen" | "F.Silk" => F_SILKS,
            "B.SilkS" | "B.Silkscreen" | "B.Silk" => B_SILKS,
            "F.Fab" => F_FAB,
            "B.Fab" => B_FAB,
            "F.CrtYd" | "F.Courtyard" => COURTYARD,
            "B.CrtYd" | "B.Courtyard" => B_CRTYD,
            "Edge.Cuts" => EDGE_CUTS,
            "Margin" => MARGIN,
            "F.Adhes" => F_ADHES,
            "B.Adhes" => B_ADHES,
            "F.Mask" => F_MASK,
            "B.Mask" => B_MASK,
            "F.Paste" => F_PASTE,
            "B.Paste" => B_PASTE,
            "Dwgs.User" => USER_DRAWINGS,
            "Cmts.User" => USER_COMMENTS,
            "Eco1.User" => USER_ECO1,
            "Eco2.User" => USER_ECO2,
            name if name.starts_with("User.") => {
                let index = name[5..].parse::<usize>().unwrap_or(1).saturating_sub(1);
                USER_LAYERS[index % USER_LAYERS.len()]
            }
            _ => Color32::from_rgb(194, 194, 194),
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
        assert_eq!(pcb::copper(9, 12), pcb::INNER_COPPER[8]);
        assert_eq!(pcb::copper(10, 12), pcb::COPPER_LOOP[0]);
    }

    #[test]
    fn theme_installs_headlessly() {
        let ctx = egui::Context::default();
        install(&ctx);
        assert_eq!(ctx.style().visuals.panel_fill, PANEL);
        assert_eq!(ctx.style().spacing.button_padding, egui::vec2(5.0, 2.0));
    }

    fn temp_theme_dir() -> PathBuf {
        std::env::temp_dir().join(format!("kaicad-theme-test-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn css_colors_parse_rgb_and_rgba() {
        assert_eq!(parse_css_color("rgb(245, 244, 239)"), Some(Color32::from_rgb(245, 244, 239)));
        assert_eq!(
            parse_css_color("rgba(220, 9, 13, 0.8)"),
            Some(Color32::from_rgba_unmultiplied(220, 9, 13, 204))
        );
        assert_eq!(parse_css_color("rgb(256, 0, 0)"), None);
        assert_eq!(parse_css_color("#ff0000"), None);
        assert_eq!(parse_css_color("rgba(1, 2, 3)"), None);
    }

    #[test]
    fn classic_palette_matches_kicad_legacy_named_colors() {
        let classic = SchematicColors::classic();
        assert_eq!(classic.background, Color32::from_rgb(255, 255, 255));
        assert_eq!(classic.wire, Color32::from_rgb(0, 132, 0));
        assert_eq!(classic.component_outline, Color32::from_rgb(0, 0, 132));
        assert_eq!(classic.component_body, Color32::from_rgb(194, 255, 255));
        assert_eq!(classic.fields, Color32::from_rgb(132, 0, 132));
        assert_eq!(classic.sheet, Color32::from_rgb(132, 0, 132));
    }

    #[test]
    fn default_palette_matches_existing_schematic_constants() {
        let colors = SchematicColors::default_theme();
        for (key, expected) in [
            ("background", schematic::BACKGROUND),
            ("grid", schematic::GRID),
            ("wire", schematic::WIRE),
            ("bus", schematic::BUS),
            ("component_body", schematic::COMPONENT_BODY),
            ("component_outline", schematic::COMPONENT_OUTLINE),
            ("pin", schematic::PIN),
            ("reference", schematic::REFERENCE),
            ("value", schematic::VALUE),
            ("fields", schematic::FIELDS),
            ("label_local", schematic::LABEL_LOCAL),
            ("label_global", schematic::LABEL_GLOBAL),
            ("label_hier", schematic::LABEL_HIERARCHICAL),
            ("worksheet", schematic::WORKSHEET),
            ("note", schematic::NOTE),
        ] {
            assert_eq!(colors.get(key), Some(expected), "key {key}");
        }
        for (key, _) in SCHEMATIC_COLOR_SLOTS {
            assert!(colors.get(key).is_some(), "slot {key} has no palette field");
        }
        assert_eq!(colors.get("missing"), None);
        let mut copy = colors;
        assert!(copy.set("wire", Color32::from_rgb(1, 2, 3)));
        assert_eq!(copy.wire, Color32::from_rgb(1, 2, 3));
        assert!(!copy.set("missing", Color32::from_rgb(1, 2, 3)));
        let builtins = builtin_schematic_themes();
        assert_eq!(builtins.len(), 2);
        assert_eq!(builtins[0].id, DEFAULT_SCHEMATIC_THEME_ID);
        assert_eq!(builtins[1].id, CLASSIC_SCHEMATIC_THEME_ID);
        assert!(builtins.iter().all(|theme| !theme.is_editable()));
    }

    #[test]
    fn parses_kicad_theme_json_with_fallback_colors() {
        let directory = temp_theme_dir();
        std::fs::create_dir_all(&directory).expect("create theme dir");
        let path = directory.join("solarized-dark.json");
        std::fs::write(
            &path,
            r##"{
                "meta": {"filename": "solarized-dark", "name": "Solarized Dark (Schematic only)", "version": 5},
                "schematic": {
                    "background": "rgb(0, 43, 54)",
                    "wire": "rgb(133, 153, 0)",
                    "erc_error": "rgba(220, 50, 47, 0.851)",
                    "override_item_colors": false
                }
            }"##,
        )
        .expect("write theme");
        let theme = parse_theme_file(&path, true).expect("theme parses");
        assert_eq!(theme.name, "Solarized Dark (Schematic only)");
        assert!(theme.read_only);
        assert!(!theme.is_editable());
        assert_eq!(theme.colors.background, Color32::from_rgb(0, 43, 54));
        assert_eq!(theme.colors.wire, Color32::from_rgb(133, 153, 0));
        assert_eq!(theme.colors.erc_error, Color32::from_rgba_unmultiplied(220, 50, 47, 217));
        assert_eq!(theme.colors.value, SchematicColors::default_theme().value);
        std::fs::remove_dir_all(directory).expect("remove theme dir");
    }

    #[test]
    fn malformed_and_non_schematic_theme_files_are_skipped() {
        let directory = temp_theme_dir();
        std::fs::create_dir_all(&directory).expect("create theme dir");
        let malformed = directory.join("broken.json");
        std::fs::write(&malformed, "{not json").expect("write malformed");
        assert!(parse_theme_file(&malformed, true).is_none());
        let board_only = directory.join("board.json");
        std::fs::write(
            &board_only,
            r#"{"meta":{"name":"Board Only"},"board":{"anchor":"rgb(1, 2, 3)"}}"#,
        )
        .expect("write board theme");
        assert!(parse_theme_file(&board_only, true).is_none());
        let unknown = directory.join("unknown.json");
        std::fs::write(
            &unknown,
            r#"{"meta":{"name":"Unknown"},"schematic":{"mystery":"rgb(1, 2, 3)"}}"#,
        )
        .expect("write unknown theme");
        assert!(parse_theme_file(&unknown, true).is_none());
        std::fs::remove_dir_all(directory).expect("remove theme dir");
    }

    #[test]
    fn saves_and_reloads_user_theme_without_overwriting() {
        let directory = temp_theme_dir();
        let mut colors = SchematicColors::default_theme();
        colors.set("background", Color32::from_rgb(12, 34, 56));
        colors.set("wire", Color32::from_rgb(200, 100, 50));
        let first =
            save_schematic_theme_in(&directory, "My Dark Theme", &colors).expect("save theme");
        assert_eq!(first.file_name().and_then(|name| name.to_str()), Some("my-dark-theme.json"));
        let text = std::fs::read_to_string(&first).expect("read theme");
        assert!(text.ends_with('\n'));
        assert!(
            text.find("\"background\"").expect("background key")
                < text.find("\"wire\"").expect("wire key")
        );
        assert_eq!(text, schematic_theme_json("My Dark Theme", &colors));
        let theme = parse_theme_file(&first, false).expect("reload theme");
        assert_eq!(theme.name, "My Dark Theme");
        assert!(theme.is_editable());
        assert_eq!(theme.colors.background, Color32::from_rgb(12, 34, 56));
        assert_eq!(theme.colors.wire, Color32::from_rgb(200, 100, 50));
        assert_eq!(theme.colors.erc_error, colors.erc_error);
        let second = save_schematic_theme_in(&directory, "My Dark Theme", &colors)
            .expect("save second theme");
        assert_ne!(first, second);
        assert_eq!(second.file_name().and_then(|name| name.to_str()), Some("my-dark-theme-2.json"));
        std::fs::remove_dir_all(directory).expect("remove theme dir");
    }
}
