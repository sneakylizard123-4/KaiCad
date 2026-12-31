//! Project symbol-library catalog resolution for the schematic editor.
//!
//! The catalog reads the project `sym-lib-table`, resolves `${KIPRJMOD}` and
//! environment variables, parses each KiCad `.kicad_sym` file, and exposes
//! entries keyed by `Library:Name`. Disabled or missing libraries are skipped
//! with a deterministic warning instead of failing the whole project. KiCad's
//! installed default symbol library table is added as read-only defaults:
//! its symbol names are indexed lazily for the chooser and each definition is
//! parsed only when a symbol is placed, compared or updated.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use core::Symbol;
use core::component::Component;
use kicad_parser::{LibraryEntry, LibraryTable, LibraryTableKind, parse_symbol_library};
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

/// Availability of a library nickname in the loaded symbol table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryAvailability {
    /// The library is present and enabled in the table.
    Included,
    /// The library is present but disabled.
    Disabled,
    /// The library is not listed in the project table.
    NotIncluded,
}

/// One symbol row shown by the symbol chooser.
///
/// Project symbols and KiCad default-library summaries share this shape so the
/// chooser can list and filter default symbols without parsing every stock
/// library up front.
#[derive(Debug, Clone)]
pub struct CatalogChoice {
    /// Library nickname.
    pub library: String,
    /// Symbol name inside the library.
    pub name: String,
    /// Cache key written to the schematic, for example `Device:R`.
    pub library_id: String,
    /// Whether the symbol is a power symbol.
    pub power: bool,
    /// Highest unit number the symbol declares.
    pub units: u32,
    /// Highest body-style number the symbol declares.
    pub body_styles: u32,
    /// Library file that provides the symbol.
    pub source_path: PathBuf,
}

#[derive(Debug, Clone)]
struct DefaultLibrarySource {
    nickname: String,
    path: PathBuf,
}

/// Pre-indexed symbol rows for KiCad default libraries.
///
/// Building the index scans default library files for symbol names, power
/// flags and unit counts. The app builds it once on first chooser use and
/// reuses it across catalog refreshes.
#[derive(Debug, Clone, Default)]
pub struct DefaultSymbolIndex {
    choices: Arc<Vec<CatalogChoice>>,
    warnings: Arc<Vec<String>>,
}

impl DefaultSymbolIndex {
    /// Scan all enabled, existing libraries in a resolved default table.
    pub fn build(defaults: Option<&LibraryTable>) -> Self {
        let Some(defaults) = defaults else {
            return Self::default();
        };
        let mut choices = Vec::new();
        let mut warnings = Vec::new();
        let mut seen = BTreeSet::new();
        for entry in &defaults.libraries {
            if entry.disabled || entry.name.trim().is_empty() || entry.uri.trim().is_empty() {
                continue;
            }
            let mut path = resolve_library_uri(&entry.uri, Path::new("."));
            if path.is_dir() {
                path = path.join(format!("{}.kicad_sym", entry.name));
            }
            if !path.is_file() {
                continue;
            }
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    for summary in scan_symbol_summaries(&text) {
                        let local =
                            summary.name.rsplit(':').next().unwrap_or(&summary.name).to_string();
                        let library_id = if summary.name.contains(':') {
                            summary.name.clone()
                        } else {
                            format!("{}:{local}", entry.name)
                        };
                        if !seen.insert(library_id.clone()) {
                            continue;
                        }
                        choices.push(CatalogChoice {
                            library: entry.name.clone(),
                            name: local,
                            library_id,
                            power: summary.power,
                            units: summary.units.max(1),
                            body_styles: summary.body_styles.max(1),
                            source_path: path.clone(),
                        });
                    }
                }
                Err(error) => warnings.push(format!("could not read {}: {error}", path.display())),
            }
        }
        choices.sort_by(|left, right| {
            left.library_id
                .to_lowercase()
                .cmp(&right.library_id.to_lowercase())
                .then_with(|| left.library_id.cmp(&right.library_id))
        });
        Self { choices: Arc::new(choices), warnings: Arc::new(warnings) }
    }

    /// Cached default symbol rows in library/name order.
    pub fn choices(&self) -> &[CatalogChoice] {
        &self.choices
    }
}

/// Resolved symbols and non-fatal loading warnings.
#[derive(Debug, Clone, Default)]
pub struct SymbolCatalog {
    entries: Vec<CatalogEntry>,
    warnings: Vec<String>,
    table: Option<LibraryTable>,
    choices: Vec<CatalogChoice>,
    choices_built: bool,
    default_sources: Vec<DefaultLibrarySource>,
    loaded_default_libraries: BTreeSet<String>,
    default_index: Option<DefaultSymbolIndex>,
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
            catalog.table = Some(table.clone());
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

    /// Load project libraries plus KiCad default libraries.
    ///
    /// Project and local libraries load as in [`SymbolCatalog::load`]. Default
    /// libraries are skipped when the project already uses their nickname.
    /// Their symbol names are indexed only when the chooser asks for matches,
    /// and each symbol definition is parsed only when it is placed, compared
    /// or updated.
    pub fn load_with_defaults(
        base: &Path,
        table: Option<&LibraryTable>,
        defaults: Option<&LibraryTable>,
    ) -> Self {
        Self::load_with_defaults_indexed(base, table, defaults, None)
    }

    /// Load project libraries plus a user global table and default libraries.
    ///
    /// Global entries are appended after project entries, so a project
    /// library shadows a global library with the same nickname. Global and
    /// project nicknames shadow default libraries.
    pub fn load_with_global_indexed(
        base: &Path,
        table: Option<&LibraryTable>,
        global: Option<&LibraryTable>,
        defaults: Option<&LibraryTable>,
        index: Option<&DefaultSymbolIndex>,
    ) -> Self {
        Self::load_with_tables_indexed(base, table, global, None, defaults, index)
    }

    /// Load project, user global, user system and installed default libraries.
    ///
    /// Project entries shadow global entries, global entries shadow system
    /// entries, and all three shadow installed defaults.
    pub fn load_with_tables_indexed(
        base: &Path,
        table: Option<&LibraryTable>,
        global: Option<&LibraryTable>,
        system: Option<&LibraryTable>,
        defaults: Option<&LibraryTable>,
        index: Option<&DefaultSymbolIndex>,
    ) -> Self {
        let combined = if global.is_some() || system.is_some() {
            let seed_version = global.or(system).and_then(|table| table.version.clone());
            let mut merged = match table {
                Some(table) => table.clone(),
                None => {
                    let path = base.join(LibraryTableKind::Symbol.file_name());
                    if path.is_file() {
                        LibraryTable::load(&path).unwrap_or_else(|_| {
                            let mut empty = LibraryTable::new(LibraryTableKind::Symbol);
                            empty.version = seed_version.clone();
                            empty
                        })
                    } else {
                        let mut empty = LibraryTable::new(LibraryTableKind::Symbol);
                        empty.version = seed_version;
                        empty
                    }
                }
            };
            let mut existing: BTreeSet<String> =
                merged.libraries.iter().map(|entry| entry.name.clone()).collect();
            for layer in [global, system].into_iter().flatten() {
                for entry in &layer.libraries {
                    if existing.insert(entry.name.clone()) {
                        merged.libraries.push(entry.clone());
                    }
                }
            }
            Some(merged)
        } else {
            None
        };
        Self::load_with_defaults_indexed(base, combined.as_ref().or(table), defaults, index)
    }

    /// Load project libraries plus default libraries with a cached index.
    ///
    /// The index avoids scanning stock library files again when the catalog is
    /// rebuilt after a project edit. It is used only for chooser rows; symbol
    /// definitions still load on demand.
    pub fn load_with_defaults_indexed(
        base: &Path,
        table: Option<&LibraryTable>,
        defaults: Option<&LibraryTable>,
        index: Option<&DefaultSymbolIndex>,
    ) -> Self {
        let mut catalog = Self::load(base, table);
        let Some(defaults) = defaults else {
            return catalog;
        };
        catalog.default_index = index.cloned();
        let mut shadowed: BTreeSet<String> = catalog
            .table
            .as_ref()
            .into_iter()
            .flat_map(|table| table.libraries.iter().map(|entry| entry.name.clone()))
            .collect();
        shadowed.extend(catalog.entries.iter().map(|entry| entry.library.clone()));
        let mut default_entries = Vec::new();
        for entry in &defaults.libraries {
            if entry.disabled
                || entry.name.trim().is_empty()
                || entry.uri.trim().is_empty()
                || shadowed.contains(&entry.name)
            {
                continue;
            }
            let mut path = resolve_library_uri(&entry.uri, base);
            if path.is_dir() {
                path = path.join(format!("{}.kicad_sym", entry.name));
            }
            if !path.is_file() {
                continue;
            }
            default_entries.push(entry.clone());
            catalog
                .default_sources
                .push(DefaultLibrarySource { nickname: entry.name.clone(), path });
        }
        if !default_entries.is_empty() {
            match catalog.table.as_mut() {
                Some(table) => table.libraries.extend(default_entries),
                None => {
                    let mut merged = LibraryTable::new(defaults.kind);
                    merged.version = defaults.version.clone();
                    merged.libraries = default_entries;
                    catalog.table = Some(merged);
                }
            }
        }
        catalog
    }

    /// Ensure default-library summaries are built for chooser search.
    fn ensure_choices(&mut self) {
        if self.choices_built {
            return;
        }
        self.choices_built = true;
        let mut choices: Vec<CatalogChoice> = self
            .entries
            .iter()
            .map(|entry| CatalogChoice {
                library: entry.library.clone(),
                name: entry.name.clone(),
                library_id: entry.library_id.clone(),
                power: entry.symbol.power,
                units: SymbolCatalog::unit_count(&entry.symbol),
                body_styles: SymbolCatalog::body_style_count(&entry.symbol),
                source_path: entry.source_path.clone(),
            })
            .collect();
        choices.sort_by(|left, right| {
            left.library_id
                .to_lowercase()
                .cmp(&right.library_id.to_lowercase())
                .then_with(|| left.library_id.cmp(&right.library_id))
        });
        let mut seen: BTreeSet<String> =
            choices.iter().map(|choice| choice.library_id.clone()).collect();
        let mut default_choices = Vec::new();
        if let Some(index) = self.default_index.clone() {
            self.warnings.extend(index.warnings.iter().cloned());
            for choice in index.choices.iter() {
                if !self.default_sources.iter().any(|source| source.nickname == choice.library) {
                    continue;
                }
                if !seen.insert(choice.library_id.clone()) {
                    continue;
                }
                default_choices.push(choice.clone());
            }
        } else {
            let sources = self.default_sources.clone();
            for source in sources {
                match std::fs::read_to_string(&source.path) {
                    Ok(text) => {
                        for summary in scan_symbol_summaries(&text) {
                            let local = summary
                                .name
                                .rsplit(':')
                                .next()
                                .unwrap_or(&summary.name)
                                .to_string();
                            let library_id = if summary.name.contains(':') {
                                summary.name.clone()
                            } else {
                                format!("{}:{local}", source.nickname)
                            };
                            if !seen.insert(library_id.clone()) {
                                continue;
                            }
                            default_choices.push(CatalogChoice {
                                library: source.nickname.clone(),
                                name: local,
                                library_id,
                                power: summary.power,
                                units: summary.units.max(1),
                                body_styles: summary.body_styles.max(1),
                                source_path: source.path.clone(),
                            });
                        }
                    }
                    Err(error) => self
                        .warnings
                        .push(format!("could not read {}: {error}", source.path.display())),
                }
            }
            default_choices.sort_by(|left, right| {
                left.library_id
                    .to_lowercase()
                    .cmp(&right.library_id.to_lowercase())
                    .then_with(|| left.library_id.cmp(&right.library_id))
            });
        }
        choices.extend(default_choices);
        self.choices = choices;
    }

    /// Chooser indices matching a power filter and case-insensitive query.
    ///
    /// Project and local symbols come first, followed by KiCad default symbols.
    pub fn matching_choices(&mut self, power_only: bool, query: &str) -> Vec<usize> {
        self.ensure_choices();
        let needle = query.trim().to_lowercase();
        self.choices
            .iter()
            .enumerate()
            .filter(|(_, choice)| {
                choice.power == power_only
                    && (needle.is_empty()
                        || choice.library_id.to_lowercase().contains(&needle)
                        || choice.name.to_lowercase().contains(&needle))
            })
            .map(|(index, _)| index)
            .collect()
    }

    /// Look up a chooser row by its index from [`SymbolCatalog::matching_choices`].
    pub fn choice(&self, index: usize) -> Option<&CatalogChoice> {
        self.choices.get(index)
    }

    /// Parse and return the full symbol for a chooser row on demand.
    pub fn load_choice(&mut self, index: usize) -> Option<CatalogEntry> {
        let library_id = self.choices.get(index)?.library_id.clone();
        self.resolve_symbol(&library_id)
    }

    /// Parse a symbol definition from a default library when it is not loaded yet.
    pub fn ensure_symbol_loaded(&mut self, library_id: &str) -> bool {
        self.resolve_symbol(library_id).is_some()
    }

    fn resolve_symbol(&mut self, library_id: &str) -> Option<CatalogEntry> {
        if let Some(entry) = self.find(library_id) {
            return Some(entry.clone());
        }
        let nickname = library_id.split(':').next().unwrap_or(library_id);
        if self.loaded_default_libraries.contains(nickname) {
            return None;
        }
        let source =
            self.default_sources.iter().find(|source| source.nickname == nickname)?.clone();
        self.loaded_default_libraries.insert(nickname.to_string());
        self.load_file(&source.nickname, &source.path);
        self.find(library_id).cloned()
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

    /// Availability of the library nickname for a `Library:Name` id.
    pub fn library_availability(&self, library_id: &str) -> LibraryAvailability {
        let nickname = library_id.split(':').next().unwrap_or(library_id);
        let Some(table) = &self.table else {
            return LibraryAvailability::NotIncluded;
        };
        match table.find(nickname) {
            Some(entry) if entry.disabled => LibraryAvailability::Disabled,
            Some(_) => LibraryAvailability::Included,
            None => LibraryAvailability::NotIncluded,
        }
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

/// One unresolved symbol that Rescue Symbols copies into a rescue library.
#[derive(Debug, Clone)]
pub struct RescueCandidate {
    /// Schematic component identifier.
    pub component_id: Uuid,
    /// Current reference designator.
    pub reference: String,
    /// Library link that the catalog cannot resolve.
    pub old_link: String,
    /// Local symbol name used inside the rescue library.
    pub local_name: String,
    /// Embedded definition copied from the schematic cache.
    pub symbol: Symbol,
}

/// Find schematic symbols whose library link does not resolve in `catalog`.
///
/// Only components with an embedded definition can be rescued. Rows are in
/// deterministic link, reference and id order.
pub fn rescue_candidates(
    data: &core::project::SchematicData,
    catalog: &SymbolCatalog,
) -> Vec<RescueCandidate> {
    let mut candidates = Vec::new();
    for component in &data.components {
        let old_link = crate::schematic::component_library_key(component);
        if old_link.is_empty() || catalog.find(&old_link).is_some() {
            continue;
        }
        let Some(embedded) = crate::schematic::resolve_schematic_symbol(data, component) else {
            continue;
        };
        let local_name = old_link
            .rsplit(':')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or(embedded.name.as_str())
            .to_string();
        let mut symbol = embedded.clone();
        symbol.name = local_name.clone();
        symbol.library = "Rescue".to_string();
        candidates.push(RescueCandidate {
            component_id: component.id,
            reference: component.reference_designator.clone(),
            old_link,
            local_name,
            symbol,
        });
    }
    candidates.sort_by(|left, right| {
        left.old_link
            .cmp(&right.old_link)
            .then(left.reference.cmp(&right.reference))
            .then(left.component_id.cmp(&right.component_id))
    });
    candidates
}

/// Write `candidates` into the rescue `.kicad_sym` file at `path`.
///
/// Existing symbols with the same local name are replaced; other symbols in
/// the file stay untouched. An existing file keeps a `.bak` backup. Returns
/// the number of symbols written.
pub fn write_rescue_library(path: &Path, candidates: &[RescueCandidate]) -> Result<usize, String> {
    if candidates.is_empty() {
        return Ok(0);
    }
    let existing = path.is_file();
    let mut library = if existing {
        kicad_parser::parse_symbol_library(path).map_err(|error| error.to_string())?
    } else {
        let mut library = core::SymbolLibrary::new("Rescue");
        library.source = core::SymbolLibrarySource::KiCad { path: path.display().to_string() };
        library
    };
    let mut changed = Vec::new();
    for candidate in candidates {
        let mut symbol = candidate.symbol.clone();
        symbol.name = candidate.local_name.clone();
        symbol.library = "Rescue".to_string();
        match library.symbols.iter_mut().find(|existing| existing.name == symbol.name) {
            Some(slot) => *slot = symbol,
            None => library.symbols.push(symbol),
        }
        changed.push(candidate.local_name.clone());
    }
    changed.sort();
    changed.dedup();
    kicad_parser::save_symbol_library(path, &library, &changed, &[])
        .map_err(|error| error.to_string())?;
    Ok(changed.len())
}

/// One proposed remap from an unresolved or legacy library link to a catalog
/// symbol with the same local name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyRemapCandidate {
    /// Current library link that the catalog cannot resolve.
    pub old_link: String,
    /// Unique catalog link with the same local symbol name.
    pub new_link: String,
    /// Number of schematic components that use `old_link`.
    pub count: usize,
}

/// Find unresolved symbol links that map to exactly one catalog symbol.
pub fn legacy_remap_candidates(
    data: &core::project::SchematicData,
    catalog: &SymbolCatalog,
) -> Vec<LegacyRemapCandidate> {
    let mut by_local: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for entry in catalog.entries() {
        by_local.entry(entry.name.to_lowercase()).or_default().push(entry.library_id.clone());
    }
    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for component in &data.components {
        let key = crate::schematic::component_library_key(component);
        *counts.entry(key).or_insert(0) += 1;
    }
    let mut rows = Vec::new();
    for (old_link, count) in counts {
        if old_link.is_empty() || catalog.find(&old_link).is_some() {
            continue;
        }
        let local = old_link.rsplit(':').next().unwrap_or(old_link.as_str()).to_lowercase();
        let Some(matches) = by_local.get(&local) else {
            continue;
        };
        let mut unique: Vec<&String> = matches.iter().filter(|link| **link != old_link).collect();
        unique.sort();
        unique.dedup();
        if unique.len() == 1 {
            rows.push(LegacyRemapCandidate { old_link, new_link: unique[0].clone(), count });
        }
    }
    rows.sort_by(|left, right| left.old_link.cmp(&right.old_link));
    rows
}

/// Compare a placed component and its embedded symbol with the catalog.
///
/// The report is deterministic. When the library is missing or disabled the
/// report explains why; otherwise it lists component field differences and
/// embedded symbol definition differences. An identical component returns a
/// single `No relevant differences detected.` line.
pub fn compare_symbol_with_library(
    catalog: &SymbolCatalog,
    component: &Component,
    embedded: Option<&Symbol>,
) -> Vec<String> {
    let library_id = if component.library_id.is_empty() {
        component.cache_lib_id()
    } else {
        component.library_id.as_str()
    };
    match catalog.library_availability(library_id) {
        LibraryAvailability::NotIncluded => {
            return vec!["The library is not included in the current configuration.".to_string()];
        }
        LibraryAvailability::Disabled => {
            return vec!["The library is not enabled in the current configuration.".to_string()];
        }
        LibraryAvailability::Included => {}
    }
    let Some(entry) = catalog.find(library_id) else {
        return vec![format!("The library no longer contains the item {library_id}.")];
    };
    let library = &entry.symbol;
    let mut lines = Vec::new();
    compare_component_fields(component, library, &mut lines);
    match embedded {
        Some(embedded) => compare_symbol_definitions(embedded, library, &mut lines),
        None => lines
            .push(format!("Embedded symbol '{library_id}' is missing from the schematic cache.")),
    }
    if lines.is_empty() {
        lines.push("No relevant differences detected.".to_string());
    }
    lines
}

fn compare_component_fields(component: &Component, library: &Symbol, lines: &mut Vec<String>) {
    let mut names: Vec<String> = Vec::new();
    for property in &component.properties {
        if property.name == "Reference" {
            continue;
        }
        if !names.contains(&property.name) {
            names.push(property.name.clone());
        }
    }
    for property in &library.properties {
        if property.name == "Reference" {
            continue;
        }
        if !names.contains(&property.name) {
            names.push(property.name.clone());
        }
    }
    for name in names {
        let schematic = component
            .properties
            .iter()
            .find(|property| property.name == name)
            .map(|p| p.value.as_str());
        let expected = library
            .properties
            .iter()
            .find(|property| property.name == name)
            .map(|p| p.value.as_str());
        match (schematic, expected) {
            (Some(left), Some(right)) if left == right => {}
            (Some(left), Some(right)) => lines.push(format!(
                "Field \"{name}\" differs: schematic \"{left}\", library \"{right}\"."
            )),
            (Some(""), None) => {}
            (Some(left), None) => lines.push(format!(
                "Field \"{name}\" is in the schematic (\"{left}\") but not in the library."
            )),
            (None, Some("")) => {}
            (None, Some(right)) => lines.push(format!(
                "Field \"{name}\" is in the library (\"{right}\") but missing from the schematic."
            )),
            (None, None) => {}
        }
    }
}

fn compare_symbol_definitions(embedded: &Symbol, library: &Symbol, lines: &mut Vec<String>) {
    if embedded.power != library.power {
        lines.push(format!(
            "Power flag differs: embedded {}, library {}.",
            embedded.power, library.power
        ));
    }
    if embedded.pin_names_visible != library.pin_names_visible {
        lines.push(format!(
            "Pin-name visibility differs: embedded {}, library {}.",
            embedded.pin_names_visible, library.pin_names_visible
        ));
    }
    if embedded.pin_numbers_visible != library.pin_numbers_visible {
        lines.push(format!(
            "Pin-number visibility differs: embedded {}, library {}.",
            embedded.pin_numbers_visible, library.pin_numbers_visible
        ));
    }
    if (embedded.pin_name_offset - library.pin_name_offset).abs() > 1e-9 {
        lines.push(format!(
            "Pin-name offset differs: embedded {}, library {}.",
            embedded.pin_name_offset, library.pin_name_offset
        ));
    }
    for name in symbol_property_names(embedded, library) {
        let left = embedded
            .properties
            .iter()
            .find(|property| property.name == name)
            .map(|p| p.value.as_str());
        let right = library
            .properties
            .iter()
            .find(|property| property.name == name)
            .map(|p| p.value.as_str());
        match (left, right) {
            (Some(a), Some(b)) if a == b => {}
            (Some(a), Some(b)) => lines.push(format!(
                "Symbol property \"{name}\" differs: embedded \"{a}\", library \"{b}\"."
            )),
            (Some(""), None) => {}
            (Some(a), None) => lines.push(format!(
                "Symbol property \"{name}\" is embedded (\"{a}\") but not in the library."
            )),
            (None, Some("")) => {}
            (None, Some(b)) => lines.push(format!(
                "Symbol property \"{name}\" is in the library (\"{b}\") but not embedded."
            )),
            (None, None) => {}
        }
    }
    let mut embedded_pins: Vec<&core::Pin> = embedded.pins.iter().collect();
    let mut library_pins: Vec<&core::Pin> = library.pins.iter().collect();
    sort_pins(&mut embedded_pins);
    sort_pins(&mut library_pins);
    if embedded_pins.len() != library_pins.len() {
        lines.push(format!(
            "Pins differ: embedded {} pin(s), library {} pin(s).",
            embedded_pins.len(),
            library_pins.len()
        ));
    }
    for (index, (left, right)) in embedded_pins.iter().zip(&library_pins).enumerate() {
        if !pins_equal(left, right) {
            lines.push(format!(
                "Pin {} differs: embedded {}, library {}.",
                index + 1,
                describe_pin(left),
                describe_pin(right)
            ));
        }
    }
    if embedded.graphics != library.graphics {
        lines.push(format!(
            "Graphics differ: embedded {} item(s), library {} item(s).",
            embedded.graphics.len(),
            library.graphics.len()
        ));
    }
}

fn symbol_property_names(left: &Symbol, right: &Symbol) -> Vec<String> {
    let mut names = Vec::new();
    for property in left.properties.iter().chain(&right.properties) {
        if !names.contains(&property.name) {
            names.push(property.name.clone());
        }
    }
    names
}

fn sort_pins(pins: &mut [&core::Pin]) {
    pins.sort_by(|left, right| {
        left.number
            .cmp(&right.number)
            .then_with(|| left.unit.cmp(&right.unit))
            .then_with(|| left.body_style.cmp(&right.body_style))
            .then_with(|| left.name.cmp(&right.name))
            .then_with(|| left.position.x.total_cmp(&right.position.x))
            .then_with(|| left.position.y.total_cmp(&right.position.y))
            .then_with(|| left.position.angle.total_cmp(&right.position.angle))
    });
}

fn pins_equal(left: &core::Pin, right: &core::Pin) -> bool {
    left.number == right.number
        && left.name == right.name
        && left.electrical_type == right.electrical_type
        && (left.position.x - right.position.x).abs() <= 1e-9
        && (left.position.y - right.position.y).abs() <= 1e-9
        && (left.position.angle - right.position.angle).abs() <= 1e-9
        && (left.length - right.length).abs() <= 1e-9
        && left.unit == right.unit
        && left.body_style == right.body_style
        && left.graphic == right.graphic
        && left.visible == right.visible
}

fn describe_pin(pin: &core::Pin) -> String {
    let electrical = match pin.electrical_type {
        core::PinType::Input => "input",
        core::PinType::Output => "output",
        core::PinType::Bidirectional => "bidirectional",
        core::PinType::Passive => "passive",
        core::PinType::Power => "power_in",
        core::PinType::PowerOut => "power_out",
        core::PinType::OpenCollector => "open_collector",
        core::PinType::OpenEmitter => "open_emitter",
        core::PinType::TriState => "tri_state",
        core::PinType::Free => "free",
        core::PinType::NoConnect => "no_connect",
        core::PinType::Unspecified => "unspecified",
    };
    format!(
        "\"{}\" \"{}\" {} at ({}, {}, {}) length {} unit {} style {}{}",
        pin.number,
        pin.name,
        electrical,
        pin.position.x,
        pin.position.y,
        pin.position.angle,
        pin.length,
        pin.unit,
        pin.body_style,
        if pin.visible { "" } else { ", hidden" }
    )
}

/// Path of KaiCad's editable user global symbol library table.
pub fn user_global_symbol_table_path() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(config.join("kaicad").join("global-sym-lib-table"))
}

/// Load the user global symbol library table when its file exists.
pub fn load_user_global_symbol_table() -> Option<LibraryTable> {
    let path = user_global_symbol_table_path()?;
    if !path.is_file() {
        return None;
    }
    LibraryTable::load(&path).ok()
}

/// Path of KaiCad's editable user system symbol library table.
pub fn user_system_symbol_table_path() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(config.join("kaicad").join("system-sym-lib-table"))
}

/// Load the user system symbol library table when its file exists.
pub fn load_user_system_symbol_table() -> Option<LibraryTable> {
    let path = user_system_symbol_table_path()?;
    if !path.is_file() {
        return None;
    }
    LibraryTable::load(&path).ok()
}

/// Discover KiCad's installed default symbol library table.
///
/// This searches the standard Linux install prefixes plus KiCad path
/// environment variables (`KICAD10_TEMPLATE_DIR`, `KICAD_TEMPLATE_DIR`,
/// `KICAD_LIBRARY_DATA`, `APPDIR`) and returns a symbol table whose entries
/// point at existing `.kicad_sym` files. Missing stock files are skipped.
/// When the stock table file is absent, a sibling `symbols` directory is
/// scanned as a fallback.
pub fn discover_default_symbol_table() -> Option<LibraryTable> {
    let template_dirs = default_template_dirs();
    for template_dir in &template_dirs {
        if let Some(table) = load_stock_symbol_table_from_template(template_dir) {
            return Some(table);
        }
    }
    for symbols_dir in default_symbol_dirs() {
        if let Some(table) = scan_stock_symbols_directory(&symbols_dir) {
            return Some(table);
        }
    }
    None
}

fn default_template_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for variable in ["KICAD10_TEMPLATE_DIR", "KICAD_TEMPLATE_DIR"] {
        if let Some(value) = non_empty_env(variable) {
            push_unique(&mut dirs, PathBuf::from(value));
        }
    }
    for variable in ["KICAD10_SYMBOL_DIR", "KICAD_SYMBOL_DIR"] {
        if let Some(value) = non_empty_env(variable)
            && let Some(parent) = PathBuf::from(value).parent()
        {
            push_unique(&mut dirs, parent.join("template"));
        }
    }
    if let Some(value) = non_empty_env("KICAD_LIBRARY_DATA") {
        push_unique(&mut dirs, PathBuf::from(value).join("template"));
    }
    if let Some(value) = non_empty_env("APPDIR") {
        push_unique(&mut dirs, PathBuf::from(value).join("share/kicad/template"));
    }
    for root in ["/usr/share/kicad", "/usr/local/share/kicad"] {
        push_unique(&mut dirs, PathBuf::from(root).join("template"));
    }
    dirs
}

fn default_symbol_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for variable in ["KICAD10_SYMBOL_DIR", "KICAD_SYMBOL_DIR"] {
        if let Some(value) = non_empty_env(variable) {
            push_unique(&mut dirs, PathBuf::from(value));
        }
    }
    if let Some(value) = non_empty_env("KICAD_LIBRARY_DATA") {
        push_unique(&mut dirs, PathBuf::from(value).join("symbols"));
    }
    if let Some(value) = non_empty_env("APPDIR") {
        push_unique(&mut dirs, PathBuf::from(value).join("share/kicad/symbols"));
    }
    for root in ["/usr/share/kicad", "/usr/local/share/kicad"] {
        push_unique(&mut dirs, PathBuf::from(root).join("symbols"));
    }
    dirs
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.trim().is_empty())
}

fn push_unique(paths: &mut Vec<PathBuf>, path: PathBuf) {
    if !paths.contains(&path) {
        paths.push(path);
    }
}

fn load_stock_symbol_table_from_template(template_dir: &Path) -> Option<LibraryTable> {
    let table_path = template_dir.join(LibraryTableKind::Symbol.file_name());
    if !table_path.is_file() {
        return None;
    }
    let table = LibraryTable::load(&table_path).ok()?;
    let root = template_dir.parent().unwrap_or(template_dir);
    let mut resolved = LibraryTable::new(LibraryTableKind::Symbol);
    resolved.version = table.version.clone();
    resolved.preserved = table.preserved.clone();
    for entry in &table.libraries {
        if entry.disabled || entry.name.trim().is_empty() || entry.uri.trim().is_empty() {
            continue;
        }
        let mut path = expand_stock_symbol_uri(&entry.uri, template_dir, root);
        if path.is_dir() {
            path = path.join(format!("{}.kicad_sym", entry.name));
        }
        if !path.is_file() {
            continue;
        }
        let mut entry = entry.clone();
        entry.uri = path.display().to_string();
        resolved.libraries.push(entry);
    }
    (!resolved.libraries.is_empty()).then_some(resolved)
}

fn scan_stock_symbols_directory(directory: &Path) -> Option<LibraryTable> {
    let read_dir = std::fs::read_dir(directory).ok()?;
    let mut files: Vec<PathBuf> = read_dir
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("kicad_sym"))
        .collect();
    files.sort();
    let mut table = LibraryTable::new(LibraryTableKind::Symbol);
    for path in files {
        let Some(stem) = path.file_stem().and_then(|value| value.to_str()) else {
            continue;
        };
        table.libraries.push(LibraryEntry::new(stem, path.display().to_string()));
    }
    (!table.libraries.is_empty()).then_some(table)
}

fn expand_stock_symbol_uri(uri: &str, template_dir: &Path, root: &Path) -> PathBuf {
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
        let value = non_empty_env(name).or_else(|| {
            if name == "KICAD_SYMBOL_DIR" || name.ends_with("_SYMBOL_DIR") {
                Some(root.join("symbols").display().to_string())
            } else if name == "KICAD_TEMPLATE_DIR" || name.ends_with("_TEMPLATE_DIR") {
                Some(template_dir.display().to_string())
            } else {
                None
            }
        });
        if let Some(value) = value {
            expanded.push_str(&value);
        }
        rest = &rest[start + 3 + end..];
    }
    expanded.push_str(rest);
    let path = PathBuf::from(expanded);
    if path.is_absolute() { path } else { template_dir.join(path) }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SymbolSummary {
    name: String,
    power: bool,
    units: u32,
    body_styles: u32,
}

#[derive(Debug, Default)]
struct ScanFrame {
    head: Option<String>,
    awaiting_name: bool,
    is_top_symbol: bool,
}

/// Collect top-level symbol names, power flags and unit counts from a
/// `.kicad_sym` document without building the full symbol structure.
fn scan_symbol_summaries(text: &str) -> Vec<SymbolSummary> {
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut stack: Vec<ScanFrame> = Vec::new();
    let mut current: Option<SymbolSummary> = None;
    let mut summaries = Vec::new();
    while index < bytes.len() {
        match bytes[index] {
            b'(' => {
                stack.push(ScanFrame::default());
                index += 1;
            }
            b')' => {
                if let Some(frame) = stack.pop()
                    && frame.is_top_symbol
                    && let Some(summary) = current.take()
                {
                    summaries.push(summary);
                }
                index += 1;
            }
            b'"' => {
                if needs_symbol_token(&stack) {
                    let (value, next) = read_quoted_value(text, index);
                    ensure_symbol_frame_value(&mut stack, value, &mut current);
                    index = next;
                } else {
                    index = skip_quoted(bytes, index);
                }
            }
            byte if byte.is_ascii_whitespace() => index += 1,
            _ => {
                let start = index;
                while index < bytes.len()
                    && !bytes[index].is_ascii_whitespace()
                    && !matches!(bytes[index], b'(' | b')' | b'"')
                {
                    index += 1;
                }
                if needs_symbol_token(&stack) {
                    let value =
                        std::str::from_utf8(&bytes[start..index]).unwrap_or_default().to_string();
                    ensure_symbol_frame_value(&mut stack, value, &mut current);
                }
            }
        }
    }
    summaries
}

fn needs_symbol_token(stack: &[ScanFrame]) -> bool {
    let Some(frame) = stack.last() else {
        return false;
    };
    let depth = stack.len();
    (frame.head.is_none() && depth <= 3) || (frame.awaiting_name && depth <= 3)
}

fn ensure_symbol_frame_value(
    stack: &mut [ScanFrame],
    value: String,
    current: &mut Option<SymbolSummary>,
) {
    let depth = stack.len();
    if depth == 0 {
        return;
    }
    if depth == 1 {
        stack[0].head = Some(value);
        return;
    }
    let root_ok = stack.first().and_then(|frame| frame.head.as_deref()) == Some("kicad_symbol_lib");
    if depth == 2 {
        let frame = &mut stack[1];
        if frame.head.is_none() {
            if root_ok && value == "symbol" {
                frame.head = Some("symbol".to_string());
                frame.is_top_symbol = true;
                frame.awaiting_name = true;
            } else {
                frame.head = Some(value);
            }
        } else if frame.is_top_symbol && frame.awaiting_name {
            frame.awaiting_name = false;
            *current = Some(SymbolSummary { name: value, power: false, units: 1, body_styles: 1 });
        }
        return;
    }
    if depth == 3 {
        let frame = &mut stack[2];
        if frame.head.is_none() {
            if value == "power" {
                if let Some(summary) = current.as_mut() {
                    summary.power = true;
                }
            } else if value == "symbol" {
                frame.awaiting_name = true;
            }
            frame.head = Some(value);
        } else if frame.awaiting_name {
            frame.awaiting_name = false;
            if let Some((unit, body_style)) = symbol_unit_body_style(&value)
                && let Some(summary) = current.as_mut()
            {
                summary.units = summary.units.max(unit.max(1));
                summary.body_styles = summary.body_styles.max(body_style.max(1));
            }
        }
    }
}

fn symbol_unit_body_style(name: &str) -> Option<(u32, u32)> {
    let mut parts = name.rsplit('_');
    let body_style = parts.next()?.parse::<u32>().ok()?;
    let unit = parts.next()?.parse::<u32>().ok()?;
    Some((unit, body_style))
}

fn read_quoted_value(text: &str, start: usize) -> (String, usize) {
    let bytes = text.as_bytes();
    let mut value = String::new();
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => return (value, index + 1),
            b'\\' => {
                index += 1;
                if index >= bytes.len() {
                    break;
                }
                let Some(character) = text[index..].chars().next() else {
                    break;
                };
                match character {
                    'n' => value.push('\n'),
                    't' => value.push('\t'),
                    other => value.push(other),
                }
                index += character.len_utf8();
            }
            _ => {
                let Some(character) = text[index..].chars().next() else {
                    break;
                };
                value.push(character);
                index += character.len_utf8();
            }
        }
    }
    (value, bytes.len())
}

fn skip_quoted(bytes: &[u8], start: usize) -> usize {
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index = (index + 2).min(bytes.len()),
            b'"' => return index + 1,
            _ => index += 1,
        }
    }
    bytes.len()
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
    fn rescue_candidates_write_unresolved_symbols_to_rescue_library() {
        let directory =
            std::env::temp_dir().join(format!("kaicad-rescue-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("create temp dir");
        write_library(&directory);
        let catalog = SymbolCatalog::load(&directory, None);
        let component = Component {
            id: uuid::Uuid::new_v4(),
            reference_designator: "R1".to_string(),
            library_id: "Device:R".to_string(),
            ..Default::default()
        };
        let data = core::project::SchematicData {
            components: vec![component],
            symbols: vec![Symbol {
                id: uuid::Uuid::new_v4(),
                name: "Device:R".to_string(),
                library: "Device".to_string(),
                pins: vec![core::Pin { number: "1".to_string(), ..core::Pin::default() }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let candidates = rescue_candidates(&data, &catalog);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].local_name, "R");
        let rescue_path = directory.join("rescue.kicad_sym");
        assert_eq!(write_rescue_library(&rescue_path, &candidates).expect("rescue writes"), 1);
        let table_path = directory.join("sym-lib-table");
        let mut table = LibraryTable::load(&table_path).expect("table loads");
        table.libraries.push(LibraryEntry::new("Rescue", "${KIPRJMOD}/rescue.kicad_sym"));
        table.save(&table_path).expect("table saves");
        let catalog = SymbolCatalog::load(&directory, None);
        let rescued = catalog.find("Rescue:R").expect("rescued symbol in catalog");
        assert_eq!(rescued.symbol.pins.len(), 1);
        assert_eq!(rescued.symbol.name, "Rescue:R");
        // Resolved symbols produce no rescue candidates.
        assert!(
            rescue_candidates(&data, &SymbolCatalog::default())
                .iter()
                .all(|candidate| candidate.old_link == "Device:R")
        );
        std::fs::remove_dir_all(directory).expect("clean temp dir");
    }

    #[test]
    fn legacy_remap_candidates_match_unique_local_symbol_names() {
        let directory = std::env::temp_dir().join(format!("kaicad-remap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("create temp dir");
        write_library(&directory);
        let catalog = SymbolCatalog::load(&directory, None);
        let component = |reference: &str, library_id: &str| Component {
            id: uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, reference.as_bytes()),
            reference_designator: reference.to_string(),
            library_id: library_id.to_string(),
            ..Default::default()
        };
        let data = core::project::SchematicData {
            components: vec![
                component("R1", "cache:R"),
                component("R2", "cache:R"),
                component("R3", "Device:GND"),
                component("R4", "Parts:R"),
                component("R5", "cache:Missing"),
            ],
            ..Default::default()
        };
        let rows = legacy_remap_candidates(&data, &catalog);
        assert_eq!(
            rows,
            vec![
                LegacyRemapCandidate {
                    old_link: "Device:GND".to_string(),
                    new_link: "Parts:GND".to_string(),
                    count: 1,
                },
                LegacyRemapCandidate {
                    old_link: "cache:R".to_string(),
                    new_link: "Parts:R".to_string(),
                    count: 2,
                },
            ]
        );
        std::fs::remove_dir_all(directory).expect("clean temp dir");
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
    fn catalog_reports_missing_and_disabled_libraries_when_comparing() {
        let directory =
            std::env::temp_dir().join(format!("kaicad-catalog-compare-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("create temp dir");
        write_library(&directory);
        let disabled = LibraryTable::parse(
            "(sym_lib_table (lib (name \"Off\")(type \"KiCad\")(uri \"${KIPRJMOD}/parts.kicad_sym\")(disabled)))",
        )
        .expect("disabled table");
        let catalog = SymbolCatalog::load(&directory, Some(&disabled));
        assert_eq!(catalog.library_availability("Off:R"), LibraryAvailability::Disabled);
        let component = Component {
            reference_designator: "R1".to_string(),
            library_id: "Off:R".to_string(),
            ..Default::default()
        };
        assert_eq!(
            compare_symbol_with_library(&catalog, &component, None),
            vec!["The library is not enabled in the current configuration.".to_string()]
        );
        let missing = Component { library_id: "Missing:R".to_string(), ..component.clone() };
        assert_eq!(catalog.library_availability("Missing:R"), LibraryAvailability::NotIncluded);
        assert_eq!(
            compare_symbol_with_library(&catalog, &missing, None),
            vec!["The library is not included in the current configuration.".to_string()]
        );
        let enabled = LibraryTable::parse(
            "(sym_lib_table (lib (name \"Parts\")(type \"KiCad\")(uri \"${KIPRJMOD}/parts.kicad_sym\")))",
        )
        .expect("enabled table");
        let catalog = SymbolCatalog::load(&directory, Some(&enabled));
        let absent_item = Component { library_id: "Parts:Z".to_string(), ..Default::default() };
        assert_eq!(
            compare_symbol_with_library(&catalog, &absent_item, None),
            vec!["The library no longer contains the item Parts:Z.".to_string()]
        );
        let resistor = catalog.find("Parts:R").expect("resistor");
        let component = Component {
            reference_designator: "R1".to_string(),
            library_id: "Parts:R".to_string(),
            properties: resistor.symbol.properties.clone(),
            ..Default::default()
        };
        assert_eq!(
            compare_symbol_with_library(&catalog, &component, Some(&resistor.symbol)),
            vec!["No relevant differences detected.".to_string()]
        );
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

    #[test]
    fn scanner_collects_symbol_names_power_and_unit_counts() {
        let summaries = scan_symbol_summaries(
            r##"(kicad_symbol_lib (version 20231120)
              (symbol "R" (property "Reference" "R")
                (symbol "R_1_1"
                  (pin passive line (at -3 0 0) (length 2) (name "~") (number "1"))))
              (symbol "GND" (power global) (property "Reference" "#PWR")
                (symbol "GND_1_1" (pin power_in line (name "GND") (number "1"))))
              (symbol "OPA" (property "Reference" "U")
                (symbol "OPA_1_1" (pin input line (name "+") (number "1")))
                (symbol "OPA_2_1" (pin output line (name "~") (number "2")))))"##,
        );
        assert_eq!(
            summaries,
            vec![
                SymbolSummary { name: "R".to_string(), power: false, units: 1, body_styles: 1 },
                SymbolSummary { name: "GND".to_string(), power: true, units: 1, body_styles: 1 },
                SymbolSummary { name: "OPA".to_string(), power: false, units: 2, body_styles: 1 },
            ]
        );
    }

    #[test]
    fn stock_table_resolves_installed_symbol_directory() {
        let directory = std::env::temp_dir().join(format!("kaicad-stock-{}", uuid::Uuid::new_v4()));
        let template_dir = directory.join("template");
        let symbols_dir = directory.join("symbols");
        std::fs::create_dir_all(&template_dir).expect("template dir");
        std::fs::create_dir_all(&symbols_dir).expect("symbols dir");
        let library_path = symbols_dir.join("Device.kicad_sym");
        std::fs::write(
            &library_path,
            r##"(kicad_symbol_lib (version 20231120)
              (symbol "R" (property "Reference" "R") (property "Value" "R")))"##,
        )
        .expect("write symbol library");
        std::fs::write(
            template_dir.join("sym-lib-table"),
            "(sym_lib_table (version 7)\n  (lib (name \"Device\")(type \"KiCad\")(uri \"${KICAD99_SYMBOL_DIR}/Device.kicad_sym\")(options \"\")(descr \"Standard symbols\"))\n  (lib (name \"Gone\")(type \"KiCad\")(uri \"${KICAD99_SYMBOL_DIR}/Gone.kicad_sym\")(options \"\")(descr \"\"))\n  (lib (name \"Off\")(type \"KiCad\")(uri \"${KICAD99_SYMBOL_DIR}/Device.kicad_sym\") (disabled)))",
        )
        .expect("write stock table");
        let table = load_stock_symbol_table_from_template(&template_dir).expect("stock table");
        assert_eq!(table.libraries.len(), 1);
        assert_eq!(table.libraries[0].name, "Device");
        assert_eq!(table.libraries[0].uri, library_path.display().to_string());
        assert_eq!(table.libraries[0].description, "Standard symbols");
        let scanned = scan_stock_symbols_directory(&symbols_dir).expect("scanned symbols");
        assert_eq!(scanned.libraries.len(), 1);
        assert_eq!(scanned.libraries[0].name, "Device");
        std::fs::remove_dir_all(directory).expect("clean temp dir");
    }

    #[test]
    fn default_libraries_are_available_lazily_and_project_libraries_win() {
        let directory =
            std::env::temp_dir().join(format!("kaicad-defaults-{}", uuid::Uuid::new_v4()));
        let project = directory.join("project");
        let template_dir = directory.join("install/template");
        let symbols_dir = directory.join("install/symbols");
        std::fs::create_dir_all(&project).expect("project dir");
        std::fs::create_dir_all(&template_dir).expect("template dir");
        std::fs::create_dir_all(&symbols_dir).expect("symbols dir");
        write_library(&project);
        let device_path = symbols_dir.join("Device.kicad_sym");
        std::fs::write(
            &device_path,
            r##"(kicad_symbol_lib (version 20231120)
              (symbol "R" (property "Reference" "R") (property "Value" "R")
                (symbol "R_1_1"
                  (pin passive line (at -3 0 0) (length 2) (name "~") (number "1"))
                  (pin passive line (at 3 0 180) (length 2) (name "~") (number "2"))))
              (symbol "GND" (power global) (property "Reference" "#PWR") (property "Value" "GND")
                (symbol "GND_1_1"
                  (pin power_in line (at 0 0 90) (length 0) (name "GND") (number "1")))))"##,
        )
        .expect("write default symbol library");
        std::fs::write(
            template_dir.join("sym-lib-table"),
            "(sym_lib_table (version 7)\n  (lib (name \"Device\")(type \"KiCad\")(uri \"${KICAD99_SYMBOL_DIR}/Device.kicad_sym\")(options \"\")(descr \"Standard symbols\")))",
        )
        .expect("write stock table");
        let defaults = load_stock_symbol_table_from_template(&template_dir).expect("stock table");
        let mut catalog = SymbolCatalog::load_with_defaults(&project, None, Some(&defaults));
        assert!(catalog.warnings().is_empty(), "{:?}", catalog.warnings());
        assert_eq!(catalog.library_availability("Parts:R"), LibraryAvailability::Included);
        assert_eq!(catalog.library_availability("Device:R"), LibraryAvailability::Included);
        assert!(catalog.find("Device:R").is_none());
        let matches = catalog.matching_choices(false, "");
        let ids: Vec<&str> = matches
            .iter()
            .map(|index| catalog.choice(*index).expect("choice").library_id.as_str())
            .collect();
        assert_eq!(ids, vec!["Parts:R", "Device:R"]);
        let power = catalog.matching_choices(true, "");
        let power_ids: Vec<&str> = power
            .iter()
            .map(|index| catalog.choice(*index).expect("choice").library_id.as_str())
            .collect();
        assert_eq!(power_ids, vec!["Parts:GND", "Device:GND"]);
        let device_choice = matches
            .iter()
            .copied()
            .find(|index| catalog.choice(*index).expect("choice").library_id == "Device:R")
            .expect("Device:R choice");
        assert_eq!(catalog.choice(device_choice).expect("choice").units, 1);
        let entry = catalog.load_choice(device_choice).expect("loaded default symbol");
        assert_eq!(entry.library_id, "Device:R");
        assert_eq!(entry.symbol.pins.len(), 2);
        assert!(catalog.find("Device:R").is_some());
        assert!(catalog.ensure_symbol_loaded("Device:GND"));
        let index = DefaultSymbolIndex::build(Some(&defaults));
        assert_eq!(index.choices().len(), 2);
        let mut cached = SymbolCatalog::load_with_defaults_indexed(
            &project,
            None,
            Some(&defaults),
            Some(&index),
        );
        let cached_ids: Vec<&str> = cached
            .matching_choices(false, "")
            .iter()
            .map(|index| cached.choice(*index).expect("choice").library_id.as_str())
            .collect();
        assert_eq!(cached_ids, vec!["Parts:R", "Device:R"]);
        let mut shadowed = LibraryTable::new(LibraryTableKind::Symbol);
        shadowed.libraries.push(LibraryEntry::new("Parts", device_path.display().to_string()));
        let mut shadowed_catalog =
            SymbolCatalog::load_with_defaults(&project, None, Some(&shadowed));
        assert!(shadowed_catalog.default_sources.is_empty());
        let matches = shadowed_catalog.matching_choices(false, "");
        let ids: Vec<&str> = matches
            .iter()
            .map(|index| shadowed_catalog.choice(*index).expect("choice").library_id.as_str())
            .collect();
        assert_eq!(ids, vec!["Parts:R"]);
        assert_eq!(shadowed_catalog.library_availability("Parts:R"), LibraryAvailability::Included);
        std::fs::remove_dir_all(directory).expect("clean temp dir");
    }

    #[test]
    fn global_libraries_load_and_project_libraries_shadow_them() {
        let directory =
            std::env::temp_dir().join(format!("kaicad-global-catalog-{}", uuid::Uuid::new_v4()));
        let project = directory.join("project");
        let global_dir = directory.join("global");
        std::fs::create_dir_all(&project).expect("project dir");
        std::fs::create_dir_all(&global_dir).expect("global dir");
        write_library(&project);
        let global_library = global_dir.join("global_parts.kicad_sym");
        std::fs::write(
            &global_library,
            r##"(kicad_symbol_lib (version 20231120)
              (symbol "G" (property "Reference" "G") (property "Value" "G")
                (symbol "G_1_1"
                  (pin passive line (at -3 0 0) (length 2) (name "~") (number "1"))
                  (pin passive line (at 3 0 180) (length 2) (name "~") (number "2")))))"##,
        )
        .expect("write global symbol library");
        let global = LibraryTable::parse(&format!(
            "(sym_lib_table (lib (name \"GlobalParts\")(type \"KiCad\")(uri \"{}\")))",
            global_library.display()
        ))
        .expect("global table parses");
        let catalog =
            SymbolCatalog::load_with_global_indexed(&project, None, Some(&global), None, None);
        assert!(catalog.find("Parts:R").is_some());
        assert!(catalog.find("GlobalParts:G").is_some());

        let shadow = LibraryTable::parse(&format!(
            "(sym_lib_table (lib (name \"Parts\")(type \"KiCad\")(uri \"{}\")))",
            global_library.display()
        ))
        .expect("shadow table parses");
        let catalog =
            SymbolCatalog::load_with_global_indexed(&project, None, Some(&shadow), None, None);
        assert!(catalog.find("Parts:R").is_some());
        assert!(catalog.find("Parts:G").is_none());
        std::fs::remove_dir_all(directory).expect("clean temp dir");
    }

    #[test]
    fn system_libraries_load_between_global_and_defaults() {
        let directory =
            std::env::temp_dir().join(format!("kaicad-system-catalog-{}", uuid::Uuid::new_v4()));
        let project = directory.join("project");
        let global_dir = directory.join("global");
        let system_dir = directory.join("system");
        std::fs::create_dir_all(&project).expect("project dir");
        std::fs::create_dir_all(&global_dir).expect("global dir");
        std::fs::create_dir_all(&system_dir).expect("system dir");
        let system_library = system_dir.join("system_parts.kicad_sym");
        std::fs::write(
            &system_library,
            r##"(kicad_symbol_lib (version 20231120)
              (symbol "S" (property "Reference" "S") (property "Value" "S")
                (symbol "S_1_1"
                  (pin passive line (at -3 0 0) (length 2) (name "~") (number "1"))
                  (pin passive line (at 3 0 180) (length 2) (name "~") (number "2")))))"##,
        )
        .expect("write system library");
        let system = LibraryTable::parse(&format!(
            "(sym_lib_table (lib (name \"SystemParts\")(type \"KiCad\")(uri \"{}\")))",
            system_library.display()
        ))
        .expect("system table parses");
        let catalog = SymbolCatalog::load_with_tables_indexed(
            &project,
            None,
            None,
            Some(&system),
            None,
            None,
        );
        assert!(catalog.find("SystemParts:S").is_some());

        let shadow_library = global_dir.join("shadow.kicad_sym");
        std::fs::copy(&system_library, &shadow_library).expect("copy shadow library");
        let global = LibraryTable::parse(&format!(
            "(sym_lib_table (lib (name \"SystemParts\")(type \"KiCad\")(uri \"{}\")))",
            shadow_library.display()
        ))
        .expect("global table parses");
        let catalog = SymbolCatalog::load_with_tables_indexed(
            &project,
            None,
            Some(&global),
            Some(&system),
            None,
            None,
        );
        let entry = catalog.find("SystemParts:S").expect("global shadows system");
        assert_eq!(entry.source_path, shadow_library);
        let _ = std::fs::remove_dir_all(directory).expect("clean temp dir");
    }
}
