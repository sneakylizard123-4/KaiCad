//! Library symbol editor state and document operations.
//!
//! The editor loads one `.kicad_sym` library from the project symbol table or
//! the project folder, edits its typed [`SymbolLibrary`] in memory, and saves
//! it back through [`kicad_parser::save_symbol_library`]. Unchanged source
//! nodes stay verbatim because the save lists only the symbols that changed.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use core::Point;
use core::component::ComponentProperty;
use core::symbol::{
    Pin, PinDirection, PinGraphic, PinPosition, PinType, Symbol, SymbolEmbeddedFile, SymbolGraphic,
    SymbolGraphicStyle,
};
use core::symbol_library::SymbolLibrary;
use kicad_parser::{LibraryTable, parse_symbol_library, save_symbol_library};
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

    /// Save the open library. Returns a short status line on success.
    pub fn save(&mut self) -> Result<String, String> {
        let Some(path) = self.library_path.clone() else {
            return Err("Open a library first.".to_string());
        };
        let Some(library) = self.library.as_mut() else {
            return Err("Open a library first.".to_string());
        };
        normalize_library(library);
        validate_library(library)?;
        let current: BTreeSet<String> =
            library.symbols.iter().map(|symbol| symbol.name.clone()).collect();
        let removed: Vec<String> = self.source_names.difference(&current).cloned().collect();
        let changed: Vec<String> = current
            .iter()
            .filter(|name| !self.source_names.contains(*name) || self.dirty.contains(*name))
            .cloned()
            .collect();
        save_symbol_library(&path, library, &changed, &removed)
            .map_err(|error| format!("Could not save {}: {error}", path.display()))?;
        let reloaded = parse_symbol_library(&path).map_err(|error| {
            format!("Saved {} but could not reload it: {error}", path.display())
        })?;
        self.source_names = reloaded.symbols.iter().map(|symbol| symbol.name.clone()).collect();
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

/// Check symbol names, fields and pins before writing.
pub fn validate_library(library: &SymbolLibrary) -> Result<(), String> {
    let mut names: BTreeSet<&str> = BTreeSet::new();
    for (index, symbol) in library.symbols.iter().enumerate() {
        let name = symbol.name.as_str();
        if name.is_empty() {
            return Err(format!("Symbol {}: enter a name.", index + 1));
        }
        if name.chars().any(char::is_whitespace) {
            return Err(format!("Symbol name '{name}' must not contain whitespace."));
        }
        if !names.insert(name) {
            return Err(format!("Duplicate symbol name '{name}'."));
        }
        let mut properties: BTreeSet<&str> = BTreeSet::new();
        for property in &symbol.properties {
            let property_name = property.name.as_str();
            if property_name.is_empty() {
                return Err(format!("Symbol '{name}': a property name is empty."));
            }
            if !properties.insert(property_name) {
                return Err(format!("Symbol '{name}': duplicate property '{property_name}'."));
            }
        }
        if !symbol.properties.iter().any(|property| property.name == "Reference") {
            return Err(format!("Symbol '{name}': add a Reference field."));
        }
        if !symbol.properties.iter().any(|property| property.name == "Value") {
            return Err(format!("Symbol '{name}': add a Value field."));
        }
        let mut pin_keys: BTreeSet<(u32, u32, &str)> = BTreeSet::new();
        for pin in &symbol.pins {
            let number = pin.number.as_str();
            if number.is_empty() {
                return Err(format!("Symbol '{name}': a pin has no number."));
            }
            if !pin_keys.insert((pin.unit.max(1), pin.body_style.max(1), number)) {
                return Err(format!("Symbol '{name}': duplicate pin number '{number}'."));
            }
            if !pin.position.x.is_finite() || !pin.position.y.is_finite() {
                return Err(format!("Symbol '{name}': pin {number} has an invalid position."));
            }
            if !pin.length.is_finite() || pin.length <= 0.0 {
                return Err(format!("Symbol '{name}': pin {number} needs a positive length."));
            }
        }
    }
    Ok(())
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
