//! Library symbol editor state and document operations.
//!
//! The editor loads one `.kicad_sym` library from the project symbol table or
//! the project folder, edits its typed [`SymbolLibrary`] in memory, and saves
//! it back through [`kicad_parser::save_symbol_library`]. Unchanged source
//! nodes stay verbatim because the save lists only the symbols that changed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use core::Point;
use core::component::ComponentProperty;
use core::symbol::{
    Pin, PinDirection, PinGraphic, PinPosition, PinType, Symbol, SymbolEmbeddedFile, SymbolGraphic,
    SymbolGraphicStyle,
};
use core::symbol_library::SymbolLibrary;
use kicad_parser::{LibraryTable, parse_symbol_library};
use uuid::Uuid;

use crate::schematic_library::resolve_library_uri;

/// One editable symbol library file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolEditorLibrary {
    /// Library nickname from the symbol table or file stem.
    pub nickname: String,
    /// Resolved `.kicad_sym` path.
    pub path: PathBuf,
}

/// Open symbol editor window state.
#[derive(Debug, Clone)]
pub struct SymbolEditorState {
    pub base: PathBuf,
    pub libraries: Vec<SymbolEditorLibrary>,
    pub library_index: Option<usize>,
    pub library_path: Option<PathBuf>,
    pub library: Option<SymbolLibrary>,
    /// Symbol names that exist in the source file on disk.
    pub source_names: BTreeSet<String>,
    /// Current symbol names with in-memory edits that must be rewritten.
    pub dirty: BTreeSet<String>,
    pub query: String,
    pub selected: Option<usize>,
    pub embed_path: String,
    /// Derived symbols mapped to their base symbol name.
    pub derived: BTreeMap<String, String>,
    pub error: Option<String>,
    pub status: Option<String>,
}

impl SymbolEditorState {
    /// Build closed state for a project base folder and its symbol table.
    pub fn new(base: PathBuf, libraries: Vec<SymbolEditorLibrary>) -> Self {
        Self {
            base,
            libraries,
            library_index: None,
            library_path: None,
            library: None,
            source_names: BTreeSet::new(),
            dirty: BTreeSet::new(),
            query: String::new(),
            selected: None,
            embed_path: String::new(),
            derived: BTreeMap::new(),
            error: None,
            status: None,
        }
    }

    /// Open the library at `index` and replace the in-memory document.
    pub fn open(&mut self, index: usize) -> Result<(), String> {
        let Some(entry) = self.libraries.get(index).cloned() else {
            return Err("Select a symbol library.".to_string());
        };
        let library = parse_symbol_library(&entry.path)
            .map_err(|error| format!("Could not read {}: {error}", entry.path.display()))?;
        self.source_names = library.symbols.iter().map(|symbol| symbol.name.clone()).collect();
        self.derived = kicad_parser::symbol_extends(&entry.path).unwrap_or_default();
        self.dirty.clear();
        self.selected = (!library.symbols.is_empty()).then_some(0);
        self.library_index = Some(index);
        self.library_path = Some(entry.path);
        self.library = Some(library);
        self.error = None;
        self.status = None;
        Ok(())
    }

    /// Select a symbol by name after opening a library, if it exists.
    pub fn select_symbol(&mut self, name: &str) {
        self.selected = self
            .library
            .as_ref()
            .and_then(|library| library.symbols.iter().position(|symbol| symbol.name == name));
    }

    /// Mark the selected symbol as changed in memory.
    pub fn mark_selected_dirty(&mut self) {
        if let Some(symbol) = self.selected_symbol() {
            let name = symbol.name.clone();
            self.dirty.insert(name);
        }
    }

    /// Currently selected symbol.
    pub fn selected_symbol(&self) -> Option<&Symbol> {
        let library = self.library.as_ref()?;
        library.symbols.get(self.selected?)
    }

    /// Mutable currently selected symbol.
    pub fn selected_symbol_mut(&mut self) -> Option<&mut Symbol> {
        let selected = self.selected?;
        self.library.as_mut()?.symbols.get_mut(selected)
    }

    /// Add a derived symbol cloned from the selected symbol, then select it.
    pub fn derive_selected(&mut self) -> Result<(), String> {
        let Some(selected) = self.selected else {
            return Err("Select a symbol first.".to_string());
        };
        let Some(library) = self.library.as_mut() else {
            return Err("Open a library first.".to_string());
        };
        let Some(base) = library.symbols.get(selected).cloned() else {
            return Err("Select a symbol first.".to_string());
        };
        let mut index = 1usize;
        let name = loop {
            let candidate = if index == 1 {
                format!("{}_Derived", base.name)
            } else {
                format!("{}_Derived{}", base.name, index)
            };
            if library.symbols.iter().all(|symbol| symbol.name != candidate) {
                break candidate;
            }
            index += 1;
        };
        let mut symbol = base.clone();
        symbol.name = name.clone();
        symbol.id = Uuid::new_v5(&base.id, format!("kaicad-derived|{name}").as_bytes());
        library.symbols.push(symbol);
        self.selected = Some(library.symbols.len() - 1);
        self.derived.insert(name.clone(), base.name.clone());
        self.dirty.insert(name);
        self.error = None;
        Ok(())
    }

    /// Base symbol name of the selected symbol, when it is derived.
    pub fn selected_base(&self) -> Option<&str> {
        let symbol = self.selected_symbol()?;
        self.derived.get(&symbol.name).map(String::as_str)
    }

    /// Set or clear the base symbol of the selected symbol.
    pub fn set_selected_base(&mut self, base: Option<String>) -> Result<(), String> {
        let Some(symbol) = self.selected_symbol() else {
            return Err("Select a symbol first.".to_string());
        };
        let name = symbol.name.clone();
        let base = base.map(|value| value.trim().to_string()).filter(|value| !value.is_empty());
        if let Some(base) = &base {
            if base == &name {
                return Err("A symbol cannot extend itself.".to_string());
            }
            if !self
                .library
                .as_ref()
                .is_some_and(|library| library.symbols.iter().any(|item| &item.name == base))
            {
                return Err(format!("Base symbol '{base}' is not in this library."));
            }
        }
        match base {
            Some(base) => {
                self.derived.insert(name.clone(), base);
            }
            None => {
                self.derived.remove(&name);
            }
        }
        self.dirty.insert(name);
        Ok(())
    }

    /// Add a new symbol with a body and two pins, then select it.
    pub fn new_symbol(&mut self) -> Result<(), String> {
        let Some(library) = self.library.as_mut() else {
            return Err("Open a library first.".to_string());
        };
        let mut index = library.symbols.len() + 1;
        let name = loop {
            let candidate = format!("NewSymbol{index}");
            if !library.symbols.iter().any(|symbol| symbol.name == candidate) {
                break candidate;
            }
            index += 1;
        };
        library.symbols.push(default_symbol(&library.name, &name));
        let selected = library.symbols.len() - 1;
        self.selected = Some(selected);
        self.dirty.insert(name);
        self.error = None;
        Ok(())
    }

    /// Delete the selected symbol from the in-memory library.
    pub fn delete_selected(&mut self) {
        let Some(selected) = self.selected else {
            return;
        };
        let Some(library) = self.library.as_mut() else {
            return;
        };
        if selected >= library.symbols.len() {
            return;
        }
        let removed = library.symbols.remove(selected);
        self.dirty.remove(&removed.name);
        self.selected = if library.symbols.is_empty() {
            None
        } else {
            Some(selected.min(library.symbols.len() - 1))
        };
        self.error = None;
    }

    /// Add a pin to the selected symbol with the next free number.
    pub fn add_pin(&mut self) -> Result<(), String> {
        let Some(symbol) = self.selected_symbol_mut() else {
            return Err("Select a symbol first.".to_string());
        };
        let mut number = symbol.pins.len() + 1;
        let next_number = loop {
            let candidate = number.to_string();
            if !symbol.pins.iter().any(|pin| pin.number == candidate) {
                break candidate;
            }
            number += 1;
        };
        let ordinal = symbol.pins.len();
        symbol.pins.push(Pin {
            id: Uuid::new_v4(),
            number: next_number,
            name: "~".to_string(),
            electrical_type: PinType::Passive,
            position: PinPosition { x: -5.08, y: 0.0, angle: 0.0 },
            direction: PinDirection::In,
            length: core::symbol::DEFAULT_PIN_LENGTH,
            unit: 1,
            body_style: 1,
            graphic: PinGraphic::Line,
            visible: true,
            source_ordinal: ordinal,
            alternates: Vec::new(),
        });
        self.mark_selected_dirty();
        self.error = None;
        Ok(())
    }

    /// Remove one pin from the selected symbol.
    pub fn remove_pin(&mut self, index: usize) {
        let Some(symbol) = self.selected_symbol_mut() else {
            return;
        };
        if index < symbol.pins.len() {
            symbol.pins.remove(index);
            self.mark_selected_dirty();
        }
    }

    /// Validation findings for the open in-memory library.
    pub fn issues(&self) -> Vec<SymbolIssue> {
        self.library
            .as_ref()
            .map_or_else(Vec::new, |library| library_issues_with_extends(library, &self.derived))
    }

    /// Save the open library. Returns a short status line on success.
    pub fn save(&mut self) -> Result<String, String> {
        let Some(path) = self.library_path.clone() else {
            return Err("Open a library first.".to_string());
        };
        let Some(library) = self.library.as_mut() else {
            return Err("Open a library first.".to_string());
        };
        normalize_library(library);
        validate_library_with_extends(library, &self.derived)?;
        let current: BTreeSet<String> =
            library.symbols.iter().map(|symbol| symbol.name.clone()).collect();
        let removed: Vec<String> = self.source_names.difference(&current).cloned().collect();
        let changed: Vec<String> = current
            .iter()
            .filter(|name| !self.source_names.contains(*name) || self.dirty.contains(*name))
            .cloned()
            .collect();
        kicad_parser::save_symbol_library_with_extends(
            &path,
            library,
            &changed,
            &removed,
            &self.derived,
        )
        .map_err(|error| format!("Could not save {}: {error}", path.display()))?;
        let reloaded = parse_symbol_library(&path).map_err(|error| {
            format!("Saved {} but could not reload it: {error}", path.display())
        })?;
        self.source_names = reloaded.symbols.iter().map(|symbol| symbol.name.clone()).collect();
        self.derived = kicad_parser::symbol_extends(&path).unwrap_or_default();
        self.dirty.clear();
        let count = reloaded.symbols.len();
        self.library = Some(reloaded);
        self.selected =
            self.selected.filter(|index| *index < count).or_else(|| (count > 0).then_some(0));
        let message = format!(
            "Saved {} ({} changed, {} removed, {} symbol(s)).",
            path.display(),
            changed.len(),
            removed.len(),
            count
        );
        self.error = None;
        self.status = Some(message.clone());
        Ok(message)
    }
}

/// List editable symbol library files from the project table and folder.
pub fn discover_libraries(base: &Path, table: Option<&LibraryTable>) -> Vec<SymbolEditorLibrary> {
    let mut libraries = Vec::new();
    let mut seen_paths: BTreeSet<PathBuf> = BTreeSet::new();
    if let Some(table) = table {
        for entry in &table.libraries {
            if entry.disabled || entry.name.trim().is_empty() || entry.uri.trim().is_empty() {
                continue;
            }
            let mut path = resolve_library_uri(&entry.uri, base);
            if path.is_dir() {
                path = path.join(format!("{}.kicad_sym", entry.name));
            }
            if path.is_file() && seen_paths.insert(path.clone()) {
                libraries.push(SymbolEditorLibrary { nickname: entry.name.clone(), path });
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(base) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|value| value.to_str()) != Some("kicad_sym") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|value| value.to_str()) else {
                continue;
            };
            if stem.ends_with(".kicad_sym") || seen_paths.contains(&path) {
                continue;
            }
            if seen_paths.insert(path.clone()) {
                libraries.push(SymbolEditorLibrary { nickname: stem.to_string(), path });
            }
        }
    }
    libraries.sort_by(|left, right| {
        left.nickname
            .to_lowercase()
            .cmp(&right.nickname.to_lowercase())
            .then_with(|| left.path.cmp(&right.path))
    });
    libraries
}

/// A new symbol with the standard fields, a body box and two pins.
pub fn default_symbol(library: &str, name: &str) -> Symbol {
    Symbol {
        id: Uuid::new_v4(),
        name: name.to_string(),
        library: library.to_string(),
        pins: vec![new_pin("1", -5.08, 0.0, 0.0, 0), new_pin("2", 5.08, 0.0, 180.0, 1)],
        graphics: vec![SymbolGraphic::Rectangle {
            start: Point::new(-2.54, 2.54),
            end: Point::new(2.54, -2.54),
            style: SymbolGraphicStyle::default(),
        }],
        pin_names_visible: true,
        pin_numbers_visible: true,
        pin_name_offset: core::symbol::DEFAULT_PIN_NAME_OFFSET,
        properties: vec![
            ComponentProperty { name: "Reference".to_string(), value: "U".to_string() },
            ComponentProperty { name: "Value".to_string(), value: name.to_string() },
            ComponentProperty { name: "Footprint".to_string(), value: String::new() },
            ComponentProperty { name: "Datasheet".to_string(), value: String::new() },
        ],
        power: false,
        power_global: false,
        embedded_files: Vec::new(),
    }
}

/// Guess a MIME type from a file name for an embedded symbol file.
pub fn embedded_file_type(name: &str) -> &'static str {
    let extension = name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" | "csv" | "cir" | "lib" | "mod" | "sp" | "spice" | "net" | "sub" | "xml" | "json" => {
            "text/plain"
        }
        _ => "application/octet-stream",
    }
}

/// Read a file from disk into an embeddable symbol file.
pub fn read_embedded_file(path: &Path) -> Result<SymbolEmbeddedFile, String> {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Choose a file to embed.".to_string())?
        .to_string();
    if name.contains('"') || name.chars().any(char::is_control) {
        return Err("The file name has characters that cannot be embedded.".to_string());
    }
    let bytes = std::fs::read(path)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    if bytes.is_empty() {
        return Err(format!("{} is empty; choose a file with data.", path.display()));
    }
    Ok(SymbolEmbeddedFile {
        file_type: embedded_file_type(&name).to_string(),
        name,
        data: crate::schematic::base64_encode(&bytes),
    })
}

fn new_pin(number: &str, x: f64, y: f64, angle: f64, ordinal: usize) -> Pin {
    Pin {
        id: Uuid::new_v4(),
        number: number.to_string(),
        name: "~".to_string(),
        electrical_type: PinType::Passive,
        position: PinPosition { x, y, angle },
        direction: PinDirection::In,
        length: core::symbol::DEFAULT_PIN_LENGTH,
        unit: 1,
        body_style: 1,
        graphic: PinGraphic::Line,
        visible: true,
        source_ordinal: ordinal,
        alternates: Vec::new(),
    }
}

/// Trim text fields before validation and save.
pub fn normalize_library(library: &mut SymbolLibrary) {
    for symbol in &mut library.symbols {
        symbol.name = symbol.name.trim().to_string();
        for property in &mut symbol.properties {
            property.name = property.name.trim().to_string();
            property.value = property.value.trim().to_string();
        }
        for pin in &mut symbol.pins {
            pin.number = pin.number.trim().to_string();
            pin.name = pin.name.trim().to_string();
        }
        for graphic in &mut symbol.graphics {
            if let SymbolGraphic::Text { text, .. } = graphic {
                text.retain(|character| character != '\0');
            }
        }
    }
}

/// Severity of one symbol library validation finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueSeverity {
    Error,
    Warning,
}

/// One validation finding shown in the Symbol Editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolIssue {
    /// Symbol name or position label that the finding refers to.
    pub symbol: Option<String>,
    pub severity: IssueSeverity,
    pub message: String,
}

/// Collect every validation error and warning in a symbol library.
///
/// Errors block saving and match [`validate_library`]. Warnings mark symbols
/// that can be saved but are incomplete, such as a symbol with no pins or no
/// graphics.
#[allow(dead_code)]
pub fn library_issues(library: &SymbolLibrary) -> Vec<SymbolIssue> {
    library_issues_with_extends(library, &BTreeMap::new())
}

/// Validation findings with derived-symbol extends relationships.
pub fn library_issues_with_extends(
    library: &SymbolLibrary,
    extends: &BTreeMap<String, String>,
) -> Vec<SymbolIssue> {
    let mut issues = Vec::new();
    let names: BTreeSet<&str> = library.symbols.iter().map(|symbol| symbol.name.as_str()).collect();
    for (index, symbol) in library.symbols.iter().enumerate() {
        let name = symbol.name.as_str();
        let label =
            if name.is_empty() { format!("Symbol {}", index + 1) } else { name.to_string() };
        let error = |message: String| SymbolIssue {
            symbol: Some(label.clone()),
            severity: IssueSeverity::Error,
            message,
        };
        if name.is_empty() {
            issues.push(error(format!("Symbol {}: enter a name.", index + 1)));
            continue;
        }
        if name.chars().any(char::is_whitespace) {
            issues.push(error(format!("Symbol name '{name}' must not contain whitespace.")));
        }
        let mut seen_names: BTreeSet<&str> = BTreeSet::new();
        for (other_index, other) in library.symbols.iter().enumerate() {
            if !seen_names.insert(other.name.as_str()) {
                if other_index == index {
                    issues.push(error(format!("Duplicate symbol name '{name}'.")));
                }
            }
        }
        let base = extends.get(name).filter(|base| !base.trim().is_empty());
        if let Some(base) = base {
            if base == name {
                issues.push(error(format!("Symbol '{name}' cannot extend itself.")));
            } else if !names.contains(base.as_str()) {
                issues.push(error(format!("Symbol '{name}' extends missing symbol '{base}'.")));
            } else {
                let mut visited: BTreeSet<&str> = BTreeSet::new();
                visited.insert(name);
                let mut current = base.as_str();
                while let Some(next) = extends.get(current).map(String::as_str) {
                    if !visited.insert(current) || next == name {
                        issues.push(error(format!(
                            "Symbol '{name}' has a cyclic extends relationship."
                        )));
                        break;
                    }
                    current = next;
                }
            }
        }
        let mut properties: BTreeSet<&str> = BTreeSet::new();
        for property in &symbol.properties {
            let property_name = property.name.as_str();
            if property_name.is_empty() {
                issues.push(error(format!("Symbol '{name}': a property name is empty.")));
                continue;
            }
            if !properties.insert(property_name) {
                issues
                    .push(error(format!("Symbol '{name}': duplicate property '{property_name}'.")));
            }
        }
        if !symbol.properties.iter().any(|property| property.name == "Reference") {
            issues.push(error(format!("Symbol '{name}': add a Reference field.")));
        }
        if !symbol.properties.iter().any(|property| property.name == "Value") {
            issues.push(error(format!("Symbol '{name}': add a Value field.")));
        }
        let mut pin_keys: BTreeSet<(u32, u32, &str)> = BTreeSet::new();
        for pin in &symbol.pins {
            let number = pin.number.as_str();
            if number.is_empty() {
                issues.push(error(format!("Symbol '{name}': a pin has no number.")));
                continue;
            }
            if !pin_keys.insert((pin.unit.max(1), pin.body_style.max(1), number)) {
                issues.push(error(format!("Symbol '{name}': duplicate pin number '{number}'.")));
            }
            if !pin.position.x.is_finite() || !pin.position.y.is_finite() {
                issues
                    .push(error(format!("Symbol '{name}': pin {number} has an invalid position.")));
            }
            if !pin.length.is_finite() || pin.length <= 0.0 {
                issues
                    .push(error(format!("Symbol '{name}': pin {number} needs a positive length.")));
            }
            for alternate in &pin.alternates {
                if alternate.name.trim().is_empty() {
                    issues.push(SymbolIssue {
                        symbol: Some(label.clone()),
                        severity: IssueSeverity::Warning,
                        message: format!(
                            "Symbol '{name}': pin {number} has an empty alternate name."
                        ),
                    });
                }
            }
        }
        if base.is_none() && symbol.pins.is_empty() {
            issues.push(SymbolIssue {
                symbol: Some(label.clone()),
                severity: IssueSeverity::Warning,
                message: format!("Symbol '{name}' has no pins."),
            });
        }
        if base.is_none() && symbol.graphics.is_empty() {
            issues.push(SymbolIssue {
                symbol: Some(label.clone()),
                severity: IssueSeverity::Warning,
                message: format!("Symbol '{name}' has no graphics."),
            });
        }
    }
    issues
}

/// Check symbol names, fields and pins before writing.
///
/// Returns the first error from [`library_issues`]. Warnings do not block a
/// save.
#[allow(dead_code)]
pub fn validate_library(library: &SymbolLibrary) -> Result<(), String> {
    validate_library_with_extends(library, &BTreeMap::new())
}

/// Check symbol names, fields, pins and derived links before writing.
pub fn validate_library_with_extends(
    library: &SymbolLibrary,
    extends: &BTreeMap<String, String>,
) -> Result<(), String> {
    library_issues_with_extends(library, extends)
        .into_iter()
        .find(|issue| issue.severity == IssueSeverity::Error)
        .map_or(Ok(()), |issue| Err(issue.message))
}

/// Sample points along a three-point arc from `start` through `mid` to `end`.
///
/// Collinear points return the three input points. Library Y points up.
pub fn arc_preview_points(start: Point, mid: Point, end: Point) -> Vec<Point> {
    let (ax, ay) = (start.x, start.y);
    let (bx, by) = (mid.x, mid.y);
    let (cx, cy) = (end.x, end.y);
    let d = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
    if d.abs() < 1e-12 {
        return vec![start, mid, end];
    }
    let a2 = ax * ax + ay * ay;
    let b2 = bx * bx + by * by;
    let c2 = cx * cx + cy * cy;
    let ux = (a2 * (by - cy) + b2 * (cy - ay) + c2 * (ay - by)) / d;
    let uy = (a2 * (cx - bx) + b2 * (ax - cx) + c2 * (bx - ax)) / d;
    let radius = ((ax - ux).powi(2) + (ay - uy).powi(2)).sqrt();
    let a0 = (ay - uy).atan2(ax - ux);
    let am = (by - uy).atan2(bx - ux);
    let a1 = (cy - uy).atan2(cx - ux);
    let normalize = |angle: f64| {
        let mut value = angle % std::f64::consts::TAU;
        if value < 0.0 {
            value += std::f64::consts::TAU;
        }
        value
    };
    let ccw = normalize(a1 - a0);
    let to_mid = normalize(am - a0);
    let sweep = if to_mid > ccw { ccw - std::f64::consts::TAU } else { ccw };
    let segments = 24;
    (0..=segments)
        .map(|step| {
            let angle = a0 + sweep * step as f64 / segments as f64;
            Point::new(ux + radius * angle.cos(), uy + radius * angle.sin())
        })
        .collect()
}

/// Bounds of a symbol's graphics and visible pins in library millimetres.
///
/// The result is `[min_x, min_y, max_x, max_y]` with library Y pointing up.
/// Returns `None` when the symbol has no drawable geometry.
pub fn symbol_preview_bounds(symbol: &Symbol) -> Option<[f64; 4]> {
    let mut bounds: Option<[f64; 4]> = None;
    let mut include = |x: f64, y: f64| {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        match &mut bounds {
            Some([min_x, min_y, max_x, max_y]) => {
                *min_x = min_x.min(x);
                *min_y = min_y.min(y);
                *max_x = max_x.max(x);
                *max_y = max_y.max(y);
            }
            None => bounds = Some([x, y, x, y]),
        }
    };
    for graphic in &symbol.graphics {
        match graphic {
            SymbolGraphic::Rectangle { start, end, .. } => {
                include(start.x, start.y);
                include(end.x, end.y);
            }
            SymbolGraphic::Polyline { points, .. } => {
                for point in points {
                    include(point.x, point.y);
                }
            }
            SymbolGraphic::Circle { center, radius, .. } => {
                include(center.x - radius, center.y - radius);
                include(center.x + radius, center.y + radius);
            }
            SymbolGraphic::Arc { start, mid, end, .. } => {
                include(start.x, start.y);
                include(mid.x, mid.y);
                include(end.x, end.y);
            }
            SymbolGraphic::Text { position, .. } => include(position.x, position.y),
        }
    }
    for pin in &symbol.pins {
        if !pin.visible {
            continue;
        }
        include(pin.position.x, pin.position.y);
        let root = pin.root_in_library();
        include(root.x, root.y);
    }
    bounds
}

#[cfg(test)]
mod tests {
    use super::{SymbolEditorState, default_symbol, discover_libraries, validate_library};
    use core::symbol_library::SymbolLibrary;
    use std::path::Path;

    fn write_library(directory: &Path) -> std::path::PathBuf {
        let path = directory.join("parts.kicad_sym");
        std::fs::write(
            &path,
            r#"(kicad_symbol_lib (version 20231120) (generator kicad_symbol_editor)
              (symbol "R" (property "Reference" "R") (property "Value" "10k") (property "Footprint" "")
                (symbol "R_1_1"
                  (rectangle (start -1 -2) (end 1 2) (stroke (width 0.2)) (fill (type none)))
                  (pin passive line (at -3 0 0) (length 2) (name "~") (number "1"))
                  (pin passive line (at 3 0 180) (length 2) (name "~") (number "2"))))
              (symbol "C" (property "Reference" "C") (property "Value" "1u") (property "Footprint" "")))"#,
        )
        .expect("write library");
        path
    }

    #[test]
    fn edit_save_and_reload_keeps_source_nodes_and_backup() {
        let directory =
            std::env::temp_dir().join(format!("kaicad-symedit-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let path = write_library(&directory);
        let original = std::fs::read_to_string(&path).expect("read");
        let libraries = discover_libraries(&directory, None);
        assert_eq!(libraries.len(), 1);
        assert_eq!(libraries[0].nickname, "parts");
        let mut state = SymbolEditorState::new(directory.clone(), libraries);
        state.open(0).expect("open");
        state.select_symbol("R");
        assert_eq!(state.selected_symbol().expect("selected").name, "R");
        assert_eq!(state.source_names.len(), 2);
        {
            let symbol = state.selected_symbol_mut().expect("selected");
            symbol
                .properties
                .iter_mut()
                .find(|property| property.name == "Value")
                .expect("Value")
                .value = "4k7".to_string();
        }
        let model_path = directory.join("model.lib");
        std::fs::write(&model_path, "* resistor model\n").expect("write model");
        let embedded = super::read_embedded_file(&model_path).expect("embed file");
        assert_eq!(embedded.name, "model.lib");
        assert_eq!(embedded.file_type, "text/plain");
        state.selected_symbol_mut().expect("selected").embedded_files.push(embedded);
        state.mark_selected_dirty();
        state.add_pin().expect("add pin");
        let status = state.save().expect("save");
        assert!(status.contains("1 changed"), "{status}");
        assert!(state.dirty.is_empty());
        assert_eq!(state.source_names.len(), 2);
        let backup = std::fs::read_to_string(path.with_extension("kicad_sym.bak")).expect("backup");
        assert_eq!(backup, original);
        let saved = std::fs::read_to_string(&path).expect("saved");
        assert!(saved.contains("\"4k7\""), "{saved}");
        assert!(saved.contains("(symbol \"C\""), "{saved}");
        assert!(saved.contains("(embedded_files"), "{saved}");
        assert!(saved.contains("(rectangle"), "{saved}");
        let symbol = state.selected_symbol().expect("reloaded");
        assert_eq!(symbol.pins.len(), 3);
        assert_eq!(symbol.embedded_files.len(), 1);
        assert_eq!(symbol.embedded_files[0].name, "model.lib");
        assert_eq!(
            symbol
                .properties
                .iter()
                .find(|property| property.name == "Value")
                .map(|property| property.value.as_str()),
            Some("4k7")
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn edits_pin_unit_body_style_and_graphic_geometry_round_trip() {
        let directory =
            std::env::temp_dir().join(format!("kaicad-symedit-units-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let path = write_library(&directory);
        let libraries = discover_libraries(&directory, None);
        let mut state = SymbolEditorState::new(directory.clone(), libraries);
        state.open(0).expect("open");
        state.select_symbol("R");
        {
            let symbol = state.selected_symbol_mut().expect("selected");
            symbol.pins[0].unit = 2;
            symbol.pins[0].body_style = 2;
            let style = symbol.graphics[0].style_mut();
            style.unit = 2;
            style.body_style = 2;
            style.stroke_width = 0.4;
            style.fill = core::symbol::SymbolFill::Background;
            symbol.graphics.push(core::symbol::SymbolGraphic::Polyline {
                points: vec![
                    core::Point::new(-1.0, 0.0),
                    core::Point::new(0.0, 1.0),
                    core::Point::new(1.0, 0.0),
                ],
                style: core::symbol::SymbolGraphicStyle::default(),
            });
            symbol.graphics.push(core::symbol::SymbolGraphic::Arc {
                start: core::Point::new(-2.0, 0.0),
                mid: core::Point::new(0.0, 2.0),
                end: core::Point::new(2.0, 0.0),
                style: core::symbol::SymbolGraphicStyle::default(),
            });
        }
        state.mark_selected_dirty();
        state.save().expect("save");
        let saved = std::fs::read_to_string(&path).expect("saved");
        assert!(saved.contains("R_2_2"), "{saved}");
        assert!(saved.contains("(fill (type background))"), "{saved}");
        assert!(saved.contains("(polyline"), "{saved}");
        assert!(saved.contains("(arc"), "{saved}");
        let reloaded = state.selected_symbol().expect("selected");
        let edited_pin =
            reloaded.pins.iter().find(|pin| pin.number == "1").expect("pin 1 reloaded");
        assert_eq!(edited_pin.unit, 2);
        assert_eq!(edited_pin.body_style, 2);
        let rectangle_style = reloaded
            .graphics
            .iter()
            .find_map(|graphic| match graphic {
                core::symbol::SymbolGraphic::Rectangle { style, .. } => Some(*style),
                _ => None,
            })
            .expect("rectangle reloaded");
        assert_eq!(rectangle_style.unit, 2);
        assert_eq!(rectangle_style.fill, core::symbol::SymbolFill::Background);
        let polyline = reloaded
            .graphics
            .iter()
            .find_map(|graphic| match graphic {
                core::symbol::SymbolGraphic::Polyline { points, .. } => Some(points),
                _ => None,
            })
            .expect("polyline reloaded");
        assert_eq!(polyline.len(), 3);
        assert!(
            reloaded
                .graphics
                .iter()
                .any(|graphic| matches!(graphic, core::symbol::SymbolGraphic::Arc { .. }))
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn derive_symbol_writes_extends_and_keeps_inherited_content() {
        let directory =
            std::env::temp_dir().join(format!("kaicad-symedit-derived-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let path = write_library(&directory);
        let libraries = discover_libraries(&directory, None);
        let mut state = SymbolEditorState::new(directory.clone(), libraries);
        state.open(0).expect("open");
        state.select_symbol("R");
        state.derive_selected().expect("derive");
        let derived_name = state.selected_symbol().expect("derived").name.clone();
        assert!(derived_name.starts_with("R_Derived"));
        assert_eq!(state.selected_base(), Some("R"));
        assert!(state.selected_symbol().expect("derived").pins.len() == 2);
        state
            .selected_symbol_mut()
            .expect("derived")
            .properties
            .iter_mut()
            .find(|property| property.name == "Value")
            .expect("Value")
            .value = "4k7-Variant".to_string();
        state.mark_selected_dirty();
        state.save().expect("save");
        let saved = std::fs::read_to_string(&path).expect("saved");
        assert!(saved.contains(&format!("(extends \"R\")")), "{saved}");
        assert!(saved.contains(&format!("\"{derived_name}\"")), "{saved}");
        assert!(!saved.contains(&format!("{derived_name}_1_1")), "{saved}");
        state.select_symbol(&derived_name);
        let reloaded = state.selected_symbol().expect("reloaded derived");
        assert_eq!(reloaded.pins.len(), 2);
        assert_eq!(state.selected_base(), Some("R"));
        assert_eq!(
            reloaded
                .properties
                .iter()
                .find(|property| property.name == "Value")
                .map(|property| property.value.as_str()),
            Some("4k7-Variant")
        );
        assert!(state.set_selected_base(Some("Missing".to_string())).is_err());
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn new_rename_delete_symbol_round_trip() {
        let directory =
            std::env::temp_dir().join(format!("kaicad-symedit-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let path = write_library(&directory);
        let libraries = discover_libraries(&directory, None);
        let mut state = SymbolEditorState::new(directory.clone(), libraries);
        state.open(0).expect("open");
        state.new_symbol().expect("new symbol");
        let created = state.selected_symbol().expect("new selected").clone();
        assert!(created.pins.len() == 2 && !created.graphics.is_empty());
        let new_index = state.selected.expect("new index");
        state.selected_symbol_mut().expect("selected").name = "LED".to_string();
        state.mark_selected_dirty();
        state.delete_selected();
        assert_eq!(state.library.as_ref().expect("library").symbols.len(), 2);
        assert!(state.selected.is_some_and(|index| index < 2));
        assert_ne!(state.selected, Some(new_index));
        // Re-add, rename and keep it.
        state.new_symbol().expect("new symbol");
        assert_eq!(state.selected, Some(new_index));
        state.selected_symbol_mut().expect("selected").name = "LED".to_string();
        state.mark_selected_dirty();
        state.save().expect("save");
        let saved = std::fs::read_to_string(&path).expect("saved");
        assert!(saved.contains("(symbol \"LED\""), "{saved}");
        assert_eq!(state.source_names.len(), 3);
        assert!(state.source_names.contains("LED"));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn validation_lists_errors_and_incomplete_symbol_warnings() {
        let mut library = SymbolLibrary::new("parts");
        let mut complete = default_symbol("parts", "A");
        complete.pins[0].alternates.push(core::symbol::PinAlternate {
            name: "ALT".to_string(),
            electrical_type: core::PinType::Input,
        });
        library.symbols.push(complete);
        let mut empty = default_symbol("parts", "B");
        empty.pins.clear();
        empty.graphics.clear();
        library.symbols.push(empty);
        let issues = super::library_issues(&library);
        assert!(
            issues.iter().all(|issue| issue.severity == super::IssueSeverity::Warning),
            "{issues:?}"
        );
        assert!(issues.iter().any(|issue| issue.message.contains("has no pins")), "{issues:?}");
        assert!(issues.iter().any(|issue| issue.message.contains("has no graphics")), "{issues:?}");
        assert_eq!(issues.len(), 2, "{issues:?}");
        assert!(super::validate_library(&library).is_ok());
        library.symbols[0].name = "BAD NAME".to_string();
        let issues = super::library_issues(&library);
        assert!(
            issues.iter().any(|issue| issue.severity == super::IssueSeverity::Error
                && issue.message.contains("whitespace")),
            "{issues:?}"
        );
        assert!(super::validate_library(&library).is_err());
    }

    #[test]
    fn preview_bounds_and_arc_points_cover_symbol_geometry() {
        let symbol = default_symbol("parts", "A");
        let bounds = super::symbol_preview_bounds(&symbol).expect("bounds");
        assert_eq!(bounds, [-5.08, -2.54, 5.08, 2.54]);
        let mut empty = default_symbol("parts", "B");
        empty.pins.clear();
        empty.graphics.clear();
        assert_eq!(super::symbol_preview_bounds(&empty), None);
        let arc = super::arc_preview_points(
            core::Point::new(1.0, 0.0),
            core::Point::new(0.0, 1.0),
            core::Point::new(-1.0, 0.0),
        );
        assert!(arc.len() > 3);
        assert!(arc[0].distance_to(&core::Point::new(1.0, 0.0)) < 1e-6);
        assert!(arc.last().expect("end").distance_to(&core::Point::new(-1.0, 0.0)) < 1e-6);
        assert!(arc.iter().any(|point| point.distance_to(&core::Point::new(0.0, 1.0)) < 1e-6));
    }

    #[test]
    fn validation_rejects_bad_names_and_duplicate_pins() {
        let mut library = SymbolLibrary::new("parts");
        let mut symbol = default_symbol("parts", "A");
        symbol.pins[1].number = "1".to_string();
        library.symbols.push(symbol);
        let error = validate_library(&library).expect_err("duplicate pin");
        assert!(error.contains("duplicate pin number"), "{error}");
        library.symbols[0].pins[1].number = "2".to_string();
        library.symbols[0].name = "BAD NAME".to_string();
        let error = validate_library(&library).expect_err("bad name");
        assert!(error.contains("whitespace"), "{error}");
        library.symbols[0].name = "A".to_string();
        library.symbols.push(default_symbol("parts", "A"));
        let error = validate_library(&library).expect_err("duplicate symbol");
        assert!(error.contains("Duplicate symbol name"), "{error}");
    }
}
