//! Project symbol-library catalog resolution for the schematic editor.
//!
//! The catalog reads the project `sym-lib-table`, resolves `${KIPRJMOD}` and
//! environment variables, parses each KiCad `.kicad_sym` file, and exposes
//! entries keyed by `Library:Name`. Disabled or missing libraries are skipped
//! with a deterministic warning instead of failing the whole project.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use core::Symbol;
use kicad_parser::{LibraryTable, LibraryTableKind, parse_symbol_library};
use uuid::Uuid;

/// One selectable library symbol.
#[derive(Debug, Clone)]
pub struct CatalogEntry {
    /// Library nickname from the table or file stem.
    pub library: String,
    /// Symbol name inside the library.
    pub name: String,
    /// Cache key written to the schematic, for example `Device:R`.
    pub library_id: String,
    /// Parsed symbol definition ready for placement.
    pub symbol: Symbol,
    /// Library file that provided the symbol.
    pub source_path: PathBuf,
}

/// Resolved symbols and non-fatal loading warnings.
#[derive(Debug, Clone, Default)]
pub struct SymbolCatalog {
    entries: Vec<CatalogEntry>,
    warnings: Vec<String>,
}

impl SymbolCatalog {
    /// Load project libraries from a symbol table and project base directory.
    pub fn load(base: &Path, table: Option<&LibraryTable>) -> Self {
        let mut catalog = Self::default();
        let loaded_table = match table {
            Some(table) => Some(table.clone()),
            None => {
                let path = base.join(LibraryTableKind::Symbol.file_name());
                if path.is_file() {
                    match LibraryTable::load(&path) {
                        Ok(table) => Some(table),
                        Err(error) => {
                            catalog
                                .warnings
                                .push(format!("could not read {}: {error}", path.display()));
                            None
                        }
                    }
                } else {
                    None
                }
            }
        };
        if let Some(table) = loaded_table {
            for entry in &table.libraries {
                if entry.disabled {
                    continue;
                }
                let mut path = resolve_library_uri(&entry.uri, base);
                if path.is_dir() {
                    path = path.join(format!("{}.kicad_sym", entry.name));
                }
                if !path.is_file() {
                    catalog.warnings.push(format!(
                        "library '{}' was not found at {}",
                        entry.name,
                        path.display()
                    ));
                    continue;
                }
                catalog.load_file(&entry.name, &path);
            }
        } else {
            catalog.scan_directory(base);
        }
        catalog
    }

    fn load_file(&mut self, library_name: &str, path: &Path) {
        match parse_symbol_library(path) {
            Ok(library) => {
                for mut symbol in library.symbols {
                    let local = symbol.name.rsplit(':').next().unwrap_or(&symbol.name).to_string();
                    let library_id = if symbol.name.contains(':') {
                        symbol.name.clone()
                    } else {
                        format!("{library_name}:{local}")
                    };
                    if self.entries.iter().any(|entry| entry.library_id == library_id) {
                        continue;
                    }
                    symbol.name = library_id.clone();
                    symbol.library = library_name.to_string();
                    symbol.id = Uuid::new_v5(
                        &Uuid::NAMESPACE_OID,
                        format!("kaicad-library-symbol|{library_id}").as_bytes(),
                    );
                    self.entries.push(CatalogEntry {
                        library: library_name.to_string(),
                        name: local,
                        library_id,
                        symbol,
                        source_path: path.to_path_buf(),
                    });
                }
            }
            Err(error) => {
                self.warnings.push(format!("could not parse {}: {error}", path.display()));
            }
        }
    }

    fn scan_directory(&mut self, base: &Path) {
        let mut files = Vec::new();
        for directory in [base.to_path_buf(), base.join("symbols")] {
            let Ok(read_dir) = std::fs::read_dir(&directory) else {
                continue;
            };
            for entry in read_dir.flatten() {
                let path = entry.path();
                if path.extension().and_then(|value| value.to_str()) == Some("kicad_sym") {
                    files.push(path);
                }
            }
        }
        files.sort();
        let mut seen = BTreeSet::new();
        for path in files {
            let Some(stem) = path.file_stem().and_then(|value| value.to_str()) else {
                continue;
            };
            if seen.insert(stem.to_string()) {
                self.load_file(stem, &path);
            }
        }
    }

    /// All loaded entries in deterministic library/name order.
    pub fn entries(&self) -> &[CatalogEntry] {
        &self.entries
    }

    /// Non-fatal loading warnings.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Entries matching a power filter and case-insensitive query.
    pub fn filtered(&self, power_only: bool, query: &str) -> Vec<usize> {
        let needle = query.trim().to_lowercase();
        let mut matches: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                entry.symbol.power == power_only
                    && (needle.is_empty()
                        || entry.library_id.to_lowercase().contains(&needle)
                        || entry.name.to_lowercase().contains(&needle))
            })
            .map(|(index, _)| index)
            .collect();
        matches.sort_by(|left, right| {
            let left = &self.entries[*left];
            let right = &self.entries[*right];
            left.library_id
                .to_lowercase()
                .cmp(&right.library_id.to_lowercase())
                .then(left.library_id.cmp(&right.library_id))
        });
        matches
    }

    /// Look up an entry by `Library:Name`.
    pub fn find(&self, library_id: &str) -> Option<&CatalogEntry> {
        self.entries.iter().find(|entry| entry.library_id == library_id)
    }

    /// Highest unit number declared by a symbol definition (at least 1).
    pub fn unit_count(symbol: &Symbol) -> u32 {
        symbol
            .pins
            .iter()
            .map(|pin| pin.unit)
            .chain(symbol.graphics.iter().map(|graphic| graphic.style().unit))
            .max()
            .unwrap_or(1)
            .max(1)
    }

    /// Highest body-style number declared by a symbol definition (at least 1).
    pub fn body_style_count(symbol: &Symbol) -> u32 {
        symbol
            .pins
            .iter()
            .map(|pin| pin.body_style)
            .chain(symbol.graphics.iter().map(|graphic| graphic.style().body_style))
            .max()
            .unwrap_or(1)
            .max(1)
    }
}

/// Resolve KiCad library URI variables against the project directory.
pub fn resolve_library_uri(uri: &str, base: &Path) -> PathBuf {
    let mut expanded = String::new();
    let mut rest = uri;
    while let Some(start) = rest.find("${") {
        expanded.push_str(&rest[..start]);
        let Some(end) = rest[start + 2..].find('}') else {
            expanded.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let name = &rest[start + 2..start + 2 + end];
        let value = if name == "KIPRJMOD" {
            Some(base.display().to_string())
        } else {
            std::env::var(name).ok()
        };
        if let Some(value) = value {
            expanded.push_str(&value);
        }
        rest = &rest[start + 3 + end..];
    }
    expanded.push_str(rest);
    let path = PathBuf::from(expanded);
    if path.is_absolute() { path } else { base.join(path) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_library(directory: &Path) -> (PathBuf, PathBuf) {
        let library = directory.join("parts.kicad_sym");
        std::fs::write(
            &library,
            r##"(kicad_symbol_lib (version 20231120)
              (symbol "R" (property "Reference" "R") (property "Value" "R")
                (symbol "R_1_1"
                  (rectangle (start -1 -2) (end 1 2) (stroke (width 0.2)) (fill (type none)))
                  (pin passive line (at -3 0 0) (length 2) (name "~") (number "1"))
                  (pin passive line (at 3 0 180) (length 2) (name "~") (number "2"))))
              (symbol "GND" (power) (property "Reference" "#PWR") (property "Value" "GND")
                (symbol "GND_1_1"
                  (pin power_in line (at 0 0 90) (length 0) (name "GND") (number "1")))))"##,
        )
        .expect("write symbol library");
        let table = directory.join("sym-lib-table");
        std::fs::write(
            &table,
            "(sym_lib_table (version 7)\n  (lib (name \"Parts\")(type \"KiCad\")(uri \"${KIPRJMOD}/parts.kicad_sym\")(options \"\")(descr \"\")))",
        )
        .expect("write symbol table");
        (library, table)
    }

    #[test]
    fn loads_project_libraries_and_filters_power_symbols() {
        let directory =
            std::env::temp_dir().join(format!("kaicad-catalog-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("create temp dir");
        let (library, _) = write_library(&directory);
        let catalog = SymbolCatalog::load(&directory, None);
        assert!(catalog.warnings().is_empty(), "{:?}", catalog.warnings());
        assert_eq!(catalog.entries().len(), 2);
        let resistor = catalog.find("Parts:R").expect("resistor entry");
        assert_eq!(resistor.symbol.pins.len(), 2);
        assert!(!resistor.symbol.power);
        assert_eq!(resistor.symbol.properties[0].name, "Reference");
        let normal = catalog.filtered(false, "");
        assert_eq!(normal.len(), 1);
        assert_eq!(catalog.entries()[normal[0]].library_id, "Parts:R");
        let power = catalog.filtered(true, "");
        assert_eq!(power.len(), 1);
        assert_eq!(catalog.entries()[power[0]].library_id, "Parts:GND");
        assert!(catalog.entries()[power[0]].symbol.power);
        assert_eq!(SymbolCatalog::unit_count(&resistor.symbol), 1);
        let _ = library;
        std::fs::remove_dir_all(directory).expect("clean temp dir");
    }

    #[test]
    fn resolves_project_and_environment_variables() {
        let base = Path::new("/tmp/project");
        assert_eq!(
            resolve_library_uri("${KIPRJMOD}/libs/Device.kicad_sym", base),
            base.join("libs/Device.kicad_sym")
        );
        assert_eq!(
            resolve_library_uri("relative.kicad_sym", base),
            base.join("relative.kicad_sym")
        );
    }
}
