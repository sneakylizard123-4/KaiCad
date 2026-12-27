//! Workspace presentation state shared by the board and schematic editors.
//!
//! This module deliberately contains no egui code. It holds the small pieces of
//! editor state that are independent of both the document model and the widget
//! toolkit so the KiCad-style shell can be tested without a native window.

use std::collections::BTreeSet;

/// Per-layer visibility for the PCB viewport.
///
/// The default representation is a set of *hidden* layers, so a newly opened
/// document shows every layer it declares. That also lets the renderer keep
/// using an empty `visible_layers` list to mean "all layers".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayerVisibility {
    hidden: BTreeSet<u16>,
}

impl LayerVisibility {
    /// Every layer visible; the default for a document that has just opened.
    pub fn all_visible() -> Self {
        Self::default()
    }

    /// Whether `layer` is currently drawn.
    pub fn is_visible(&self, layer: u16) -> bool {
        !self.hidden.contains(&layer)
    }

    /// Toggle one layer. Returns its new visibility.
    pub fn toggle(&mut self, layer: u16) -> bool {
        if self.hidden.remove(&layer) {
            true
        } else {
            self.hidden.insert(layer);
            false
        }
    }

    /// Make `layer` the only visible layer in `available`.
    ///
    /// Layers in `available` other than `layer` are hidden. Layers outside
    /// `available` are left untouched so a caller can show only one copper
    /// layer without disturbing non-copper visibility.
    pub fn show_only(&mut self, available: impl IntoIterator<Item = u16>, layer: u16) {
        for id in available {
            if id == layer {
                self.hidden.remove(&id);
            } else {
                self.hidden.insert(id);
            }
        }
    }

    /// Show every layer.
    pub fn show_all(&mut self) {
        self.hidden.clear();
    }

    /// Number of explicitly hidden layers.
    pub fn hidden_count(&self) -> usize {
        self.hidden.len()
    }

    /// Layers to hide in a render request.
    pub fn hidden_layers(&self) -> Vec<u16> {
        self.hidden.iter().copied().collect()
    }

    /// Visible layers for a renderer that treats an empty list as "all".
    ///
    /// `available` supplies the complete ordered layer list. When no layer is
    /// hidden this returns an empty vector, preserving the renderer fast path.
    /// When every available layer is hidden, the result contains `u16::MAX`,
    /// an id no board layer uses, so no layer is drawn instead of all layers.
    pub fn visible_layers(&self, available: impl IntoIterator<Item = u16>) -> Vec<u16> {
        if self.hidden.is_empty() {
            return Vec::new();
        }
        let visible: Vec<u16> = available.into_iter().filter(|id| self.is_visible(*id)).collect();
        if visible.is_empty() { vec![u16::MAX] } else { visible }
    }
}

/// Canvas grid presets, in millimetres.
///
/// The values mirror the sizes KiCad offers for metric board editing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridSetting {
    /// Grid pitch in millimetres.
    pub pitch_mm: f64,
    /// Whether the grid points are painted on the canvas.
    pub visible: bool,
}

impl Default for GridSetting {
    fn default() -> Self {
        Self { pitch_mm: 1.0, visible: true }
    }
}

impl GridSetting {
    /// Metric grid pitches offered by the board editor, in millimetres.
    pub const PRESETS_MM: [f64; 8] = [0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 2.54];

    /// Clamp a requested pitch to a positive, finite value.
    pub fn with_pitch(pitch_mm: f64) -> Self {
        let pitch_mm =
            if pitch_mm.is_finite() && pitch_mm > 0.0 { pitch_mm.clamp(0.001, 100.0) } else { 1.0 };
        Self { pitch_mm, visible: true }
    }

    /// Human-readable pitch for the status bar.
    pub fn label(&self) -> String {
        format!("{} mm", trim_decimal(self.pitch_mm))
    }

    /// Select the next preset larger than the current pitch, wrapping around.
    pub fn next(&mut self) {
        let current = self.pitch_mm;
        self.pitch_mm = Self::PRESETS_MM
            .into_iter()
            .find(|pitch| *pitch > current + f64::EPSILON)
            .unwrap_or(Self::PRESETS_MM[0]);
    }

    /// Select the next preset smaller than the current pitch, wrapping around.
    pub fn previous(&mut self) {
        let current = self.pitch_mm;
        self.pitch_mm = Self::PRESETS_MM
            .into_iter()
            .rev()
            .find(|pitch| *pitch < current - f64::EPSILON)
            .unwrap_or(Self::PRESETS_MM[Self::PRESETS_MM.len() - 1]);
    }
}

/// KiCad's default schematic editor grid sizes, in millimetres.
///
/// Mirrors `APP_SETTINGS_BASE::DefaultGridSizeList()` for `eeschema`: 100, 50,
/// 25 and 10 mils. Index 1 (50 mils) is KiCad's default schematic grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SchematicGridSetting {
    index: usize,
}

impl Default for SchematicGridSetting {
    fn default() -> Self {
        Self { index: 1 }
    }
}

impl SchematicGridSetting {
    /// KiCad's schematic grid presets in millimetres.
    pub const PRESETS_MM: [f64; 4] = [2.54, 1.27, 0.635, 0.254];

    /// Current grid pitch in millimetres.
    pub fn pitch_mm(self) -> f64 {
        Self::PRESETS_MM[self.index.min(Self::PRESETS_MM.len() - 1)]
    }

    /// Current preset index.
    pub fn index(self) -> usize {
        self.index
    }

    /// Resolve a pitch that matches a KiCad schematic grid preset.
    pub fn from_pitch_mm(pitch_mm: f64) -> Option<Self> {
        if !pitch_mm.is_finite() {
            return None;
        }
        Self::PRESETS_MM
            .iter()
            .position(|preset| (preset - pitch_mm).abs() <= 1e-6)
            .map(|index| Self { index })
    }

    /// Select the next grid preset in KiCad list order, wrapping around.
    pub fn next(&mut self) {
        self.index = (self.index + 1) % Self::PRESETS_MM.len();
    }

    /// Select the previous grid preset in KiCad list order, wrapping around.
    pub fn previous(&mut self) {
        self.index = (self.index + Self::PRESETS_MM.len() - 1) % Self::PRESETS_MM.len();
    }

    /// Grid pitch without a unit suffix, matching KiCad's status bar field.
    pub fn value_text(self, units: Units) -> String {
        let value = match units {
            Units::Millimetres => self.pitch_mm(),
            Units::Mils => self.pitch_mm() / 0.0254,
        };
        trim_decimal(value)
    }

    /// Grid pitch with the user's unit suffix, matching KiCad's hotkey popup.
    pub fn label(self, units: Units) -> String {
        format!("{} {}", self.value_text(units), units.suffix())
    }
}

/// Coordinate units used by the status bar and coordinate read-out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Units {
    /// Millimetres.
    Millimetres,
    /// Thousandths of an inch, as commonly used by KiCad's imperial mode.
    Mils,
}

impl Units {
    /// Toggle between metric and imperial units.
    pub fn toggled(self) -> Self {
        match self {
            Self::Millimetres => Self::Mils,
            Self::Mils => Self::Millimetres,
        }
    }

    /// Short suffix for a value in these units.
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Millimetres => "mm",
            Self::Mils => "mil",
        }
    }

    /// Unit name used by KiCad's status-bar units field.
    pub fn status_suffix(self) -> &'static str {
        match self {
            Self::Millimetres => "mm",
            Self::Mils => "mils",
        }
    }

    /// Render a millimetre value for a compact coordinate read-out.
    pub fn format(self, millimetres: f64) -> String {
        let value = match self {
            Self::Millimetres => millimetres,
            Self::Mils => millimetres / 0.0254,
        };
        format!("{} {}", trim_decimal(value), self.suffix())
    }
}

fn trim_decimal(value: f64) -> String {
    let value = if value.abs() < 0.000_000_5 { 0.0 } else { value };
    let mut text = format!("{value:.3}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_visibility_defaults_to_all_visible() {
        let visibility = LayerVisibility::all_visible();
        assert!(visibility.is_visible(0));
        assert_eq!(visibility.hidden_count(), 0);
        assert!(visibility.visible_layers([0, 1]).is_empty());
    }

    #[test]
    fn toggling_layers_updates_the_visible_set() {
        let mut visibility = LayerVisibility::all_visible();
        assert!(!visibility.toggle(0));
        assert_eq!(visibility.hidden_layers(), vec![0]);
        assert!(!visibility.is_visible(0));
        assert_eq!(visibility.visible_layers([0, 1]), vec![1]);
        assert!(visibility.toggle(0));
        assert!(visibility.visible_layers([0, 1]).is_empty());
    }

    #[test]
    fn hiding_every_layer_does_not_show_all_layers_again() {
        let mut visibility = LayerVisibility::all_visible();
        visibility.toggle(0);
        visibility.toggle(1);
        let visible = visibility.visible_layers([0, 1]);
        assert!(!visible.is_empty());
        assert!(!visible.contains(&0));
        assert!(!visible.contains(&1));
    }

    #[test]
    fn show_only_limits_changes_to_the_supplied_layers() {
        let mut visibility = LayerVisibility::all_visible();
        visibility.toggle(9);
        visibility.show_only([0, 1, 2], 1);
        assert_eq!(visibility.visible_layers([0, 1, 2]), vec![1]);
        assert!(!visibility.is_visible(0));
        assert!(!visibility.is_visible(9));
        visibility.show_all();
        assert!(visibility.visible_layers([0, 1, 2]).is_empty());
    }

    #[test]
    fn grid_presets_step_in_both_directions_and_wrap() {
        let mut grid = GridSetting::default();
        assert!((grid.pitch_mm - 1.0).abs() < f64::EPSILON);
        grid.next();
        assert!((grid.pitch_mm - 2.0).abs() < f64::EPSILON);
        grid.next();
        assert!((grid.pitch_mm - 2.54).abs() < f64::EPSILON);
        grid.next();
        assert!((grid.pitch_mm - 0.025).abs() < f64::EPSILON);
        grid.previous();
        assert!((grid.pitch_mm - 2.54).abs() < f64::EPSILON);
    }

    #[test]
    fn grid_rejects_invalid_pitch() {
        assert!((GridSetting::with_pitch(f64::NAN).pitch_mm - 1.0).abs() < f64::EPSILON);
        assert!((GridSetting::with_pitch(0.0).pitch_mm - 1.0).abs() < f64::EPSILON);
        assert!((GridSetting::with_pitch(-2.0).pitch_mm - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn units_format_compact_metric_and_imperial_values() {
        assert_eq!(Units::Millimetres.format(12.7), "12.7 mm");
        assert_eq!(Units::Mils.format(12.7), "500 mil");
        assert_eq!(Units::Mils.status_suffix(), "mils");
        assert_eq!(Units::Millimetres.format(-0.0), "0 mm");
        assert_eq!(Units::Millimetres.toggled(), Units::Mils);
    }

    #[test]
    fn schematic_grid_uses_kicad_presets_and_cycles_in_list_order() {
        let mut grid = SchematicGridSetting::default();
        assert!((grid.pitch_mm() - 1.27).abs() < 1e-9);
        grid.next();
        assert!((grid.pitch_mm() - 0.635).abs() < 1e-9);
        grid.next();
        assert!((grid.pitch_mm() - 0.254).abs() < 1e-9);
        grid.next();
        assert!((grid.pitch_mm() - 2.54).abs() < 1e-9);
        grid.previous();
        assert!((grid.pitch_mm() - 0.254).abs() < 1e-9);
        assert_eq!(grid.value_text(Units::Millimetres), "0.254");
        assert_eq!(grid.label(Units::Millimetres), "0.254 mm");
        assert_eq!(grid.label(Units::Mils), "10 mil");
        assert_eq!(
            SchematicGridSetting::from_pitch_mm(0.635).map(SchematicGridSetting::index),
            Some(2)
        );
        assert_eq!(SchematicGridSetting::from_pitch_mm(0.5), None);
        assert_eq!(SchematicGridSetting::from_pitch_mm(f64::NAN), None);
    }
}
