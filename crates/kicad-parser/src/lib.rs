//! Deterministic KiCad symbol-library and PCB import/export support.
//!
//! KiCad's file format is an import/export target only; it never becomes
//! KaiCad's internal representation. This crate reads `.kicad_sym` symbol
//! libraries into [`core::SymbolLibrary`], and reads/writes the supported
//! subsets of `.kicad_pcb` boards and `.kicad_sch` schematics through [`pcb`]
//! and [`schematic`].
//!
//! The parser deliberately implements only the S-expression constructs KaiCad
//! can represent. It never panics on malformed input and performs no I/O
//! beyond the requested file.

pub mod library_table;
pub mod pcb;
pub mod project;
pub mod schematic;

use std::fmt;
use std::path::Path;

use std::collections::{BTreeMap, BTreeSet};

use core::symbol::{
    Pin, PinAlternate, PinDirection, PinPosition, PinType, Symbol, SymbolEmbeddedFile,
};
use core::symbol_library::{SymbolLibrary, SymbolLibrarySource};
pub use library_table::{
    LibraryEntry, LibraryTable, LibraryTableKind, load_library_table, parse_library_table,
    save_library_table, write_library_table,
};
pub use pcb::{
    FootprintImport, PcbImport, footprint_property_fields, load_footprint, load_pcb,
    parse_footprint, parse_pcb, save_footprint, save_pcb, write_footprint, write_pcb,
};
pub use project::ProjectBundle;
pub use schematic::{
    NetClassPattern, ProjectFile, SchematicImport, SchematicTitleBlock, load_schematic,
    load_schematic_hierarchy, paper_size_mm, parse_schematic, read_title_block, save_schematic,
    save_schematic_hierarchy, set_embedded_symbol, sheet_document, wildcard_match, write_schematic,
    write_title_block,
};
use uuid::Uuid;

/// Errors raised while reading a KiCad symbol library.
#[derive(Debug)]
pub enum ParseError {
    /// The file could not be read.
    Io(std::io::Error),
    /// The document is not well-formed S-expression syntax.
    Syntax(String),
    /// The document is valid syntax but not a supported KiCad construct.
    Unsupported(String),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "I/O error: {error}"),
            Self::Syntax(message) => write!(f, "syntax error: {message}"),
            Self::Unsupported(message) => write!(f, "unsupported KiCad construct: {message}"),
        }
    }
}

impl std::error::Error for ParseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Syntax(_) | Self::Unsupported(_) => None,
        }
    }
}

impl From<std::io::Error> for ParseError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// Parse a KiCad `.kicad_sym` file and return a [`SymbolLibrary`].
///
/// Symbol ids are derived deterministically from the library and symbol names,
/// so parsing the same content always produces the same ids. Pins map name,
/// number, electrical type, position and direction; unsupported graphical data
/// is ignored.
pub fn parse_symbol_library(path: impl AsRef<Path>) -> Result<SymbolLibrary, ParseError> {
    let path = path.as_ref();
    let document = std::fs::read_to_string(path)?;
    let root = parse_document(&document)?;
    let items =
        root.items().ok_or_else(|| ParseError::Syntax("expected a top-level list".to_string()))?;

    match items.first().and_then(SExpr::atom) {
        Some("kicad_symbol_lib") => {}
        Some(other) => {
            return Err(ParseError::Unsupported(format!(
                "expected a kicad_symbol_lib document, found '{other}'"
            )));
        }
        None => return Err(ParseError::Syntax("empty top-level list".to_string())),
    }

    let name = library_name(path);
    let mut nodes = BTreeMap::new();
    for item in items.iter().skip(1) {
        if item.head() == Some("symbol") {
            let symbol_name = item
                .items()
                .and_then(|values| values.get(1))
                .and_then(SExpr::atom)
                .ok_or_else(|| ParseError::Syntax("symbol is missing its name".to_string()))?
                .to_string();
            nodes.insert(symbol_name, item);
        }
    }
    let mut cache = BTreeMap::new();
    let mut visiting = Vec::new();
    let mut symbols = Vec::with_capacity(nodes.len());
    for symbol_name in nodes.keys() {
        symbols.push(resolve_symbol(symbol_name, &nodes, &name, &mut cache, &mut visiting)?);
    }

    let id = library_id(&name, &symbols);
    let source = SymbolLibrarySource::KiCad { path: path.display().to_string() };

    Ok(SymbolLibrary { id, name, source, symbols })
}

/// Use the file stem as the library name, as KiCad files do not record one.
fn library_name(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .unwrap_or("library")
        .to_string()
}

/// Render a `.kicad_sym` document from a typed library.
///
/// Every symbol in `library` is written with KaiCad's serializer. The header
/// uses KiCad's current library version and a KaiCad generator name.
pub fn write_symbol_library(library: &SymbolLibrary) -> Result<String, ParseError> {
    let mut output = String::from("(kicad_symbol_lib (version 20231120) (generator kaicad)\n");
    for symbol in &library.symbols {
        output.push_str("  ");
        output.push_str(&schematic::symbol_expression(symbol).to_source());
        output.push('\n');
    }
    output.push_str(")\n");
    Ok(output)
}

/// Render a `.kicad_sym` document that keeps unchanged source constructs.
///
/// `source` is the previous file text. Root nodes and symbol nodes that are
/// not listed in `changed` or `removed` stay as they were. Symbols named in
/// `changed` are rewritten from `library`, and symbols named in `removed` are
/// dropped. A changed name that is not in the source is added at the end.
pub fn write_symbol_library_with_source(
    library: &SymbolLibrary,
    source: &str,
    changed: &[String],
    removed: &[String],
) -> Result<String, ParseError> {
    write_symbol_library_with_source_and_extends(
        library,
        source,
        changed,
        removed,
        &BTreeMap::new(),
    )
}

/// Read the `(extends "base")` map from a `.kicad_sym` source file.
///
pub fn symbol_extends(path: impl AsRef<Path>) -> Result<BTreeMap<String, String>, ParseError> {
    let source = std::fs::read_to_string(path)?;
    symbol_extends_from_source(&source)
}

/// Read the `(extends "base")` map from `.kicad_sym` text.
///
pub fn symbol_extends_from_source(source: &str) -> Result<BTreeMap<String, String>, ParseError> {
    let root = parse_document(source)?;
    let items =
        root.items().ok_or_else(|| ParseError::Syntax("expected a top-level list".to_string()))?;
    if items.first().and_then(SExpr::atom) != Some("kicad_symbol_lib") {
        return Err(ParseError::Unsupported("expected a kicad_symbol_lib document".to_string()));
    }
    let mut extends = BTreeMap::new();
    for item in items.iter().skip(1) {
        if item.head() != Some("symbol") {
            continue;
        }
        let Some(name) = item.items().and_then(|values| values.get(1)).and_then(SExpr::atom) else {
            continue;
        };
        if let Some(base) = item
            .child("extends")
            .and_then(|values| values.get(1))
            .and_then(SExpr::atom)
            .map(|value| value.rsplit(':').next().unwrap_or(value).to_string())
        {
            extends.insert(name.to_string(), base);
        }
    }
    Ok(extends)
}

fn symbol_expression_with_extends(
    symbol: &Symbol,
    base: Option<&str>,
) -> Result<SExpr, ParseError> {
    let Some(base) = base.filter(|base| !base.trim().is_empty()) else {
        return Ok(schematic::symbol_expression(symbol));
    };
    let mut output = String::new();
    output.push_str(&format!("(symbol {}\n", quote_symbol_text(&symbol.name)));
    output.push_str(&format!("  (extends {})\n", quote_symbol_text(base)));
    for property in &symbol.properties {
        output.push_str(&format!(
            "  (property {} {} (at 0 0 0) (effects (font (size 1.27 1.27))))\n",
            quote_symbol_text(&property.name),
            quote_symbol_text(&property.value)
        ));
    }
    output.push_str(")\n");
    parse_document(&output)
}

fn quote_symbol_text(value: &str) -> String {
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// Render a symbol library, preserving extends relationships.
///
pub fn write_symbol_library_with_extends(
    library: &SymbolLibrary,
    extends: &BTreeMap<String, String>,
) -> Result<String, ParseError> {
    let mut output = String::from("(kicad_symbol_lib (version 20231120) (generator kaicad)\n");
    for symbol in &library.symbols {
        let expression =
            symbol_expression_with_extends(symbol, extends.get(&symbol.name).map(String::as_str))?;
        output.push_str("  ");
        output.push_str(&expression.to_source());
        output.push('\n');
    }
    output.push_str(")\n");
    Ok(output)
}

/// Render a `.kicad_sym` document and preserve `extends` relationships.
///
pub fn write_symbol_library_with_source_and_extends(
    library: &SymbolLibrary,
    source: &str,
    changed: &[String],
    removed: &[String],
    extends: &BTreeMap<String, String>,
) -> Result<String, ParseError> {
    let root = parse_document(source)?;
    let items =
        root.items().ok_or_else(|| ParseError::Syntax("expected a top-level list".to_string()))?;
    match items.first().and_then(SExpr::atom) {
        Some("kicad_symbol_lib") => {}
        Some(other) => {
            return Err(ParseError::Unsupported(format!(
                "expected a kicad_symbol_lib document, found '{other}'"
            )));
        }
        None => return Err(ParseError::Syntax("empty top-level list".to_string())),
    }
    let changed_names: BTreeSet<&str> = changed.iter().map(String::as_str).collect();
    let removed_names: BTreeSet<&str> = removed.iter().map(String::as_str).collect();
    let mut children: Vec<SExpr> = Vec::new();
    let mut written: BTreeSet<String> = BTreeSet::new();
    for item in items.iter().skip(1) {
        if item.head() == Some("symbol") {
            let name = item
                .items()
                .and_then(|values| values.get(1))
                .and_then(SExpr::atom)
                .unwrap_or_default()
                .to_string();
            if removed_names.contains(name.as_str()) {
                continue;
            }
            if changed_names.contains(name.as_str()) {
                if let Some(symbol) = library.symbols.iter().find(|item| item.name == name) {
                    children.push(symbol_expression_with_extends(
                        symbol,
                        extends.get(&name).map(String::as_str),
                    )?);
                    written.insert(name);
                }
                continue;
            }
            written.insert(name);
            children.push(item.clone());
        } else {
            children.push(item.clone());
        }
    }
    for name in &changed_names {
        if written.contains(*name) {
            continue;
        }
        if let Some(symbol) = library.symbols.iter().find(|item| item.name == *name) {
            children.push(symbol_expression_with_extends(
                symbol,
                extends.get(*name).map(String::as_str),
            )?);
        }
    }
    let mut output = String::from("(kicad_symbol_lib");
    for child in &children {
        output.push_str("\n  ");
        output.push_str(&child.to_source());
    }
    output.push_str("\n)\n");
    Ok(output)
}

/// Save a symbol library to a `.kicad_sym` path.
///
/// An existing file is read first so unchanged constructs stay in place and a
/// sibling `.bak` copy is written before the new file replaces it. When the
/// file does not exist, every symbol is written fresh.
pub fn save_symbol_library(
    path: impl AsRef<Path>,
    library: &SymbolLibrary,
    changed: &[String],
    removed: &[String],
) -> Result<(), ParseError> {
    save_symbol_library_with_extends(path, library, changed, removed, &BTreeMap::new())
}

/// Save a symbol library and preserve derived-symbol `extends` links.
///
pub fn save_symbol_library_with_extends(
    path: impl AsRef<Path>,
    library: &SymbolLibrary,
    changed: &[String],
    removed: &[String],
    extends: &BTreeMap<String, String>,
) -> Result<(), ParseError> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let existing = std::fs::read_to_string(path).ok();
    let text = match existing.as_deref() {
        Some(source) => write_symbol_library_with_source_and_extends(
            library, source, changed, removed, extends,
        )?,
        None => write_symbol_library_with_extends(library, extends)?,
    };
    if let Some(source) = existing {
        let backup = path.with_extension("kicad_sym.bak");
        std::fs::write(&backup, source)?;
    }
    std::fs::write(path, text)?;
    Ok(())
}

/// Derive the library id from its name and the symbol ids it contains.
fn library_id(name: &str, symbols: &[Symbol]) -> Uuid {
    let mut seed = format!("kicad-library|{name}");
    for symbol in symbols {
        seed.push('|');
        seed.push_str(&symbol.id.to_string());
    }
    Uuid::new_v5(&Uuid::NAMESPACE_OID, seed.as_bytes())
}

fn resolve_symbol(
    name: &str,
    nodes: &BTreeMap<String, &SExpr>,
    library: &str,
    cache: &mut BTreeMap<String, Symbol>,
    visiting: &mut Vec<String>,
) -> Result<Symbol, ParseError> {
    if let Some(symbol) = cache.get(name) {
        return Ok(symbol.clone());
    }
    let Some(node) = nodes.get(name) else {
        return Err(ParseError::Unsupported(format!(
            "symbol '{name}' is not defined in library '{library}'"
        )));
    };
    let parsed = parse_symbol(node, library)?;
    let extends = node
        .child("extends")
        .and_then(|values| values.get(1))
        .and_then(SExpr::atom)
        .map(|value| value.rsplit(':').next().unwrap_or(value).to_string());
    let Some(base_name) = extends else {
        cache.insert(name.to_string(), parsed.clone());
        return Ok(parsed);
    };
    if visiting.iter().any(|item| item == name) || !nodes.contains_key(&base_name) {
        cache.insert(name.to_string(), parsed.clone());
        return Ok(parsed);
    }
    visiting.push(name.to_string());
    let base = resolve_symbol(&base_name, nodes, library, cache, visiting)?;
    visiting.pop();
    let derived = inherit_symbol(&base, parsed, node);
    cache.insert(name.to_string(), derived.clone());
    Ok(derived)
}

fn inherit_symbol(base: &Symbol, child: Symbol, node: &SExpr) -> Symbol {
    let mut properties = base.properties.clone();
    for property in &child.properties {
        if let Some(existing) = properties.iter_mut().find(|item| item.name == property.name) {
            *existing = property.clone();
        } else {
            properties.push(property.clone());
        }
    }
    let has_pin_names = node.child("pin_names").is_some();
    let has_pin_numbers = node.child("pin_numbers").is_some();
    let has_power = node.child("power").is_some();
    let pins = if child.pins.is_empty() {
        base.pins
            .iter()
            .enumerate()
            .map(|(ordinal, pin)| {
                let mut inherited = pin.clone();
                inherited.id = Uuid::new_v5(
                    &Uuid::NAMESPACE_OID,
                    format!("kicad-pin|{}|{}|{ordinal}", child.id, inherited.number).as_bytes(),
                );
                inherited
            })
            .collect()
    } else {
        child.pins.clone()
    };
    Symbol {
        id: child.id,
        name: child.name,
        pins,
        library: child.library,
        graphics: if child.graphics.is_empty() { base.graphics.clone() } else { child.graphics },
        pin_names_visible: if has_pin_names {
            child.pin_names_visible
        } else {
            base.pin_names_visible
        },
        pin_numbers_visible: if has_pin_numbers {
            child.pin_numbers_visible
        } else {
            base.pin_numbers_visible
        },
        pin_name_offset: if has_pin_names { child.pin_name_offset } else { base.pin_name_offset },
        properties,
        power: if has_power { child.power } else { base.power },
        power_global: if has_power { child.power_global } else { base.power_global },
        embedded_files: if child.embedded_files.is_empty() {
            base.embedded_files.clone()
        } else {
            child.embedded_files
        },
    }
}

pub(crate) fn parse_symbol(node: &SExpr, library: &str) -> Result<Symbol, ParseError> {
    let items =
        node.items().ok_or_else(|| ParseError::Syntax("symbol must be a list".to_string()))?;
    let name = items
        .get(1)
        .and_then(SExpr::atom)
        .ok_or_else(|| ParseError::Syntax("symbol is missing its name".to_string()))?
        .to_string();

    let id =
        Uuid::new_v5(&Uuid::NAMESPACE_OID, format!("kicad-symbol|{library}|{name}").as_bytes());

    let mut pins = Vec::new();
    let mut graphics = Vec::new();
    let mut pin_names_visible = true;
    let mut pin_numbers_visible = true;
    let mut pin_name_offset = core::symbol::DEFAULT_PIN_NAME_OFFSET;
    let mut properties = Vec::new();
    let mut power = false;
    let mut power_global = false;
    let mut embedded_files = Vec::new();
    for item in items.iter().skip(2) {
        match item.head() {
            Some("property") => {
                let values = item.items().unwrap_or_default();
                if let (Some(name), Some(value)) =
                    (values.get(1).and_then(SExpr::atom), values.get(2).and_then(SExpr::atom))
                {
                    properties.push(core::component::ComponentProperty {
                        name: name.to_string(),
                        value: value.to_string(),
                    });
                }
            }
            Some("power") => {
                power = true;
                power_global = item.items().is_some_and(|values| {
                    values.iter().skip(1).any(|v| v.atom() == Some("global"))
                });
            }
            Some("embedded_files") => {
                for file in item.items().unwrap_or_default().iter().skip(1) {
                    if file.head() != Some("file") {
                        continue;
                    }
                    let Some(name) =
                        file.items().and_then(|values| values.get(1)).and_then(SExpr::atom)
                    else {
                        continue;
                    };
                    let file_type = file
                        .child("type")
                        .and_then(|values| values.get(1))
                        .and_then(SExpr::atom)
                        .unwrap_or_default()
                        .to_string();
                    let data = file
                        .child("data")
                        .and_then(|values| values.get(1))
                        .and_then(SExpr::atom)
                        .unwrap_or_default()
                        .to_string();
                    embedded_files.push(SymbolEmbeddedFile {
                        name: name.to_string(),
                        file_type,
                        data,
                    });
                }
            }
            Some("_" | "extends") => {}
            _ => {}
        }
    }
    collect_symbol_body(
        node,
        id,
        &mut pins,
        &mut graphics,
        &mut pin_names_visible,
        &mut pin_numbers_visible,
        &mut pin_name_offset,
        None,
    )?;

    Ok(Symbol {
        id,
        name,
        pins,
        library: library.to_string(),
        graphics,
        pin_names_visible,
        pin_numbers_visible,
        pin_name_offset,
        properties,
        power,
        power_global,
        embedded_files,
    })
}

/// Collect symbol graphics and pins, including nested unit/body-style symbols.
#[allow(clippy::too_many_arguments)]
fn collect_symbol_body(
    node: &SExpr,
    symbol_id: Uuid,
    pins: &mut Vec<Pin>,
    graphics: &mut Vec<core::symbol::SymbolGraphic>,
    pin_names_visible: &mut bool,
    pin_numbers_visible: &mut bool,
    pin_name_offset: &mut f64,
    context: Option<(u32, u32)>,
) -> Result<(), ParseError> {
    let Some(items) = node.items() else {
        return Ok(());
    };

    for item in items {
        match item.head() {
            Some("pin") => {
                let mut pin = parse_pin(item, symbol_id, pins.len())?;
                if let Some((unit, body_style)) = context {
                    if item.child("unit").is_none() {
                        pin.unit = unit;
                    }
                    if item.child("convert").is_none() {
                        pin.body_style = body_style;
                    }
                }
                pins.push(pin);
            }
            Some("rectangle") => {
                let mut graphic = parse_symbol_rectangle(item)?;
                apply_graphic_context(&mut graphic, item, context);
                graphics.push(graphic);
            }
            Some("polyline") => {
                let mut graphic = parse_symbol_polyline(item)?;
                apply_graphic_context(&mut graphic, item, context);
                graphics.push(graphic);
            }
            Some("circle") => {
                let mut graphic = parse_symbol_circle(item)?;
                apply_graphic_context(&mut graphic, item, context);
                graphics.push(graphic);
            }
            Some("arc") => {
                let mut graphic = parse_symbol_arc(item)?;
                apply_graphic_context(&mut graphic, item, context);
                graphics.push(graphic);
            }
            Some("text") => {
                let mut graphic = parse_symbol_text(item)?;
                apply_graphic_context(&mut graphic, item, context);
                graphics.push(graphic);
            }
            Some("pin_names") => {
                if has_hide_flag(item) {
                    *pin_names_visible = false;
                }
                if let Some(offset) = child_number(item, "offset") {
                    *pin_name_offset = offset;
                }
            }
            Some("pin_numbers") => {
                if has_hide_flag(item) {
                    *pin_numbers_visible = false;
                }
            }
            Some("symbol") => {
                let child_context = item
                    .items()
                    .and_then(|items| items.get(1))
                    .and_then(SExpr::atom)
                    .and_then(symbol_unit_body_style)
                    .or(context);
                collect_symbol_body(
                    item,
                    symbol_id,
                    pins,
                    graphics,
                    pin_names_visible,
                    pin_numbers_visible,
                    pin_name_offset,
                    child_context,
                )?;
            }
            _ => {}
        }
    }

    Ok(())
}

/// Parse the trailing `_<unit>_<body-style>` suffix of a nested symbol name.
fn symbol_unit_body_style(name: &str) -> Option<(u32, u32)> {
    let mut parts = name.rsplit('_');
    let body_style = parts.next()?.parse::<u32>().ok()?;
    let unit = parts.next()?.parse::<u32>().ok()?;
    Some((unit, body_style))
}

fn apply_graphic_context(
    graphic: &mut core::symbol::SymbolGraphic,
    node: &SExpr,
    context: Option<(u32, u32)>,
) {
    let Some((unit, body_style)) = context else {
        return;
    };
    let style = graphic.style_mut();
    if node.child("unit").is_none() {
        style.unit = unit;
    }
    if node.child("convert").is_none() {
        style.body_style = body_style;
    }
}

fn parse_pin(node: &SExpr, symbol_id: Uuid, ordinal: usize) -> Result<Pin, ParseError> {
    let items = node.items().ok_or_else(|| ParseError::Syntax("pin must be a list".to_string()))?;
    let electrical = items
        .get(1)
        .and_then(SExpr::atom)
        .ok_or_else(|| ParseError::Syntax("pin is missing its electrical type".to_string()))?;
    let graphic_style = items.get(2).and_then(SExpr::atom).unwrap_or("line");
    let number = node
        .child("number")
        .and_then(|items| items.get(1))
        .and_then(SExpr::atom)
        .ok_or_else(|| ParseError::Syntax("pin is missing its number".to_string()))?
        .to_string();
    let name = node
        .child("name")
        .and_then(|items| items.get(1))
        .and_then(SExpr::atom)
        .unwrap_or_default()
        .to_string();
    let length = node
        .child("length")
        .and_then(|items| items.get(1))
        .and_then(SExpr::atom)
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(core::symbol::DEFAULT_PIN_LENGTH);
    let unit = child_u32(node, "unit").unwrap_or(1);
    let body_style = child_u32(node, "convert").unwrap_or(1);
    let visible = !has_hide_flag(node);
    let alternates = node
        .items()
        .unwrap_or_default()
        .iter()
        .filter(|item| item.head() == Some("alternate"))
        .filter_map(|item| {
            let values = item.items()?;
            Some(PinAlternate {
                name: values.get(1)?.atom()?.to_string(),
                electrical_type: pin_type(values.get(2).and_then(SExpr::atom).unwrap_or_default()),
            })
        })
        .collect();
    let graphic = match graphic_style {
        "line" => core::symbol::PinGraphic::Line,
        "inverted" => core::symbol::PinGraphic::Inverted,
        "clock" => core::symbol::PinGraphic::Clock,
        "inverted_clock" => core::symbol::PinGraphic::InvertedClock,
        "input_low" => core::symbol::PinGraphic::InputLow,
        "clock_low" => core::symbol::PinGraphic::ClockLow,
        "output_low" => core::symbol::PinGraphic::OutputLow,
        "edge_clock_high" => core::symbol::PinGraphic::EdgeClockHigh,
        "non_logic" => core::symbol::PinGraphic::NonLogic,
        other => core::symbol::PinGraphic::Unsupported(other.to_string()),
    };

    let id = Uuid::new_v5(
        &Uuid::NAMESPACE_OID,
        format!("kicad-pin|{symbol_id}|{number}|{ordinal}").as_bytes(),
    );

    Ok(Pin {
        id,
        number,
        name,
        electrical_type: pin_type(electrical),
        position: pin_position(node)?,
        direction: pin_direction(electrical),
        length,
        unit,
        body_style,
        graphic,
        visible,
        source_ordinal: ordinal,
        alternates,
    })
}

fn parse_symbol_rectangle(node: &SExpr) -> Result<core::symbol::SymbolGraphic, ParseError> {
    let start = parse_xy_child(node, "start")?;
    let end = parse_xy_child(node, "end")?;
    let style = parse_graphic_style(node);
    Ok(core::symbol::SymbolGraphic::Rectangle { start, end, style })
}

fn parse_symbol_circle(node: &SExpr) -> Result<core::symbol::SymbolGraphic, ParseError> {
    let center = parse_xy_child(node, "center")?;
    let radius = node
        .child("radius")
        .and_then(|items| items.get(1))
        .and_then(SExpr::atom)
        .and_then(|value| value.parse::<f64>().ok())
        .ok_or_else(|| ParseError::Syntax("circle is missing radius".to_string()))?;
    let style = parse_graphic_style(node);
    Ok(core::symbol::SymbolGraphic::Circle { center, radius, style })
}

fn parse_symbol_polyline(node: &SExpr) -> Result<core::symbol::SymbolGraphic, ParseError> {
    let pts = node
        .child("pts")
        .ok_or_else(|| ParseError::Syntax("polyline is missing pts".to_string()))?;
    let mut points = Vec::new();
    for point in pts.iter().skip(1) {
        if point.head() != Some("xy") {
            continue;
        }
        let values = point.items().unwrap_or_default();
        points.push(core::Point::new(
            parse_number_at(values, 1, "polyline x")?,
            parse_number_at(values, 2, "polyline y")?,
        ));
    }
    let style = parse_graphic_style(node);
    Ok(core::symbol::SymbolGraphic::Polyline { points, style })
}

fn parse_symbol_arc(node: &SExpr) -> Result<core::symbol::SymbolGraphic, ParseError> {
    let start = parse_xy_child(node, "start")?;
    let mid = parse_xy_child(node, "mid")?;
    let end = parse_xy_child(node, "end")?;
    let style = parse_graphic_style(node);
    Ok(core::symbol::SymbolGraphic::Arc { start, mid, end, style })
}

fn parse_symbol_text(node: &SExpr) -> Result<core::symbol::SymbolGraphic, ParseError> {
    let items = node.items().unwrap_or_default();
    let text = items
        .get(1)
        .and_then(SExpr::atom)
        .ok_or_else(|| ParseError::Syntax("symbol text is missing its string".to_string()))?
        .to_string();
    let at = node
        .child("at")
        .ok_or_else(|| ParseError::Syntax("symbol text is missing its position".to_string()))?;
    let position = core::Point::new(
        parse_number_at(at, 1, "symbol text x")?,
        parse_number_at(at, 2, "symbol text y")?,
    );
    // Symbol-library text stores its angle in tenths of a degree.
    let tenths = at
        .get(3)
        .and_then(SExpr::atom)
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .unwrap_or(0.0);
    let rotation = ((tenths / 10.0) % 360.0 + 360.0) % 360.0;
    let effects = node.child("effects").unwrap_or(&[]);
    let font_size = effects
        .iter()
        .find_map(|item| {
            let values = item.items()?;
            (values.first()?.atom()? == "font").then_some(values)
        })
        .and_then(|font| {
            font.iter().find_map(|item| {
                let values = item.items()?;
                (values.first()?.atom()? == "size").then_some(values)
            })
        })
        .and_then(|size| {
            parse_number_at(size, if size.len() > 2 { 2 } else { 1 }, "symbol text size").ok()
        })
        .filter(|size| *size > 0.0)
        .unwrap_or(1.27);
    let mut justify = [false; 4];
    if let Some(justify_items) = effects.iter().find_map(|item| {
        let values = item.items()?;
        (values.first()?.atom()? == "justify").then_some(values)
    }) {
        for token in justify_items.iter().skip(1).filter_map(SExpr::atom) {
            match token {
                "left" => justify[0] = true,
                "right" => justify[1] = true,
                "top" => justify[2] = true,
                "bottom" => justify[3] = true,
                _ => {}
            }
        }
    }
    let hidden = has_hide_flag(node) || effects.iter().any(|item| item.atom() == Some("hide"));
    Ok(core::symbol::SymbolGraphic::Text {
        text,
        position,
        rotation,
        font_size,
        justify_left: justify[0],
        justify_right: justify[1],
        justify_top: justify[2],
        justify_bottom: justify[3],
        hidden,
        style: parse_graphic_style(node),
    })
}

fn has_hide_flag(node: &SExpr) -> bool {
    item_has_flag(node, "hide")
        || node
            .child("hide")
            .and_then(|values| values.get(1))
            .and_then(SExpr::atom)
            .is_some_and(|value| matches!(value, "yes" | "true" | "1"))
}

fn parse_graphic_style(node: &SExpr) -> core::symbol::SymbolGraphicStyle {
    let stroke_width = node
        .child("stroke")
        .and_then(|stroke| child_list(stroke, "width"))
        .and_then(|width| width.get(1))
        .and_then(SExpr::atom)
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(core::symbol::DEFAULT_SYMBOL_STROKE_WIDTH);
    let fill = node
        .child("fill")
        .and_then(|fill| child_list(fill, "type"))
        .and_then(|kind| kind.get(1))
        .and_then(SExpr::atom)
        .map(|kind| match kind {
            "outline" => core::symbol::SymbolFill::Outline,
            "background" => core::symbol::SymbolFill::Background,
            _ => core::symbol::SymbolFill::None,
        })
        .unwrap_or(core::symbol::SymbolFill::None);
    core::symbol::SymbolGraphicStyle {
        unit: child_u32(node, "unit").unwrap_or(1),
        body_style: child_u32(node, "convert").unwrap_or(1),
        stroke_width,
        fill,
    }
}

fn parse_xy_child(node: &SExpr, name: &str) -> Result<core::Point, ParseError> {
    let child = node.child(name).ok_or_else(|| ParseError::Syntax(format!("{name} is missing")))?;
    Ok(core::Point::new(parse_number_at(child, 1, name)?, parse_number_at(child, 2, name)?))
}

fn item_has_flag(node: &SExpr, flag: &str) -> bool {
    node.items().is_some_and(|items| items.iter().any(|item| item.atom() == Some(flag)))
}

fn child_u32(node: &SExpr, name: &str) -> Option<u32> {
    node.child(name)?.get(1)?.atom()?.parse::<u32>().ok()
}

fn child_number(node: &SExpr, name: &str) -> Option<f64> {
    node.child(name)?.get(1)?.atom()?.parse::<f64>().ok()
}

fn child_list<'a>(items: &'a [SExpr], name: &str) -> Option<&'a [SExpr]> {
    items.iter().find_map(|item| {
        let items = item.items()?;
        (items.first()?.atom()? == name).then_some(items)
    })
}

fn parse_number_at(items: &[SExpr], index: usize, field: &str) -> Result<f64, ParseError> {
    let value = items
        .get(index)
        .and_then(SExpr::atom)
        .ok_or_else(|| ParseError::Syntax(format!("{field} is missing")))?;
    let parsed = value
        .parse::<f64>()
        .map_err(|_| ParseError::Syntax(format!("invalid {field} '{value}'")))?;
    if !parsed.is_finite() {
        return Err(ParseError::Unsupported(format!("{field} must be finite")));
    }
    Ok(parsed)
}

/// Parse a pin's `(at x y angle)` position in KiCad symbol space.
///
/// Coordinates are stored in millimetres without axis conversion; `angle` is
/// KiCad's pin orientation in degrees. A missing `at` defaults to the origin
/// and a missing angle defaults to zero.
fn pin_position(node: &SExpr) -> Result<PinPosition, ParseError> {
    let Some(at) = node.child("at") else {
        return Ok(PinPosition::default());
    };

    let x = parse_coordinate(at, 1)?;
    let y = parse_coordinate(at, 2)?;
    let angle = match at.get(3).and_then(SExpr::atom) {
        Some(value) => value
            .parse::<f64>()
            .map_err(|_| ParseError::Syntax(format!("invalid pin angle '{value}'")))?,
        None => 0.0,
    };

    Ok(PinPosition { x, y, angle })
}

fn parse_coordinate(at: &[SExpr], index: usize) -> Result<f64, ParseError> {
    let value = at
        .get(index)
        .and_then(SExpr::atom)
        .ok_or_else(|| ParseError::Syntax("pin 'at' is missing a coordinate".to_string()))?;

    value
        .parse::<f64>()
        .map_err(|_| ParseError::Syntax(format!("invalid pin coordinate '{value}'")))
}

/// Derive the signal direction from KiCad's electrical type.
fn pin_direction(electrical: &str) -> PinDirection {
    match electrical {
        "input" => PinDirection::In,
        "output" => PinDirection::Out,
        "bidirectional" | "tri_state" => PinDirection::InOut,
        _ => PinDirection::Unspecified,
    }
}

/// Map KiCad electrical types; unknown non-standard types preserve the pin as
/// unspecified rather than dropping it.
fn pin_type(kicad: &str) -> PinType {
    match kicad {
        "input" => PinType::Input,
        "output" => PinType::Output,
        "bidirectional" => PinType::Bidirectional,
        "passive" => PinType::Passive,
        "free" => PinType::Free,
        "power_in" => PinType::Power,
        "power_out" => PinType::PowerOut,
        "open_collector" => PinType::OpenCollector,
        "open_emitter" => PinType::OpenEmitter,
        "tri_state" => PinType::TriState,
        "no_connect" => PinType::NoConnect,
        _ => PinType::Unspecified,
    }
}

/// A parsed S-expression: an atom, a quoted string or a list of expressions.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SExpr {
    Atom(String),
    Quoted(String),
    List(Vec<SExpr>),
}

impl SExpr {
    pub(crate) fn atom(&self) -> Option<&str> {
        match self {
            Self::Atom(value) | Self::Quoted(value) => Some(value),
            Self::List(_) => None,
        }
    }

    pub(crate) fn items(&self) -> Option<&[SExpr]> {
        match self {
            Self::List(items) => Some(items),
            Self::Atom(_) | Self::Quoted(_) => None,
        }
    }

    /// Render this expression as canonical S-expression source.
    pub(crate) fn to_source(&self) -> String {
        let mut output = String::new();
        self.write_source(&mut output);
        output
    }

    fn write_source(&self, output: &mut String) {
        match self {
            Self::Atom(value) => output.push_str(value),
            Self::Quoted(value) => write_quoted(output, value),
            Self::List(items) => {
                output.push('(');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        output.push(' ');
                    }
                    item.write_source(output);
                }
                output.push(')');
            }
        }
    }

    /// First atom of a list, i.e. the expression's keyword.
    pub(crate) fn head(&self) -> Option<&str> {
        self.items()?.first()?.atom()
    }

    /// First direct child list whose keyword is `name`.
    pub(crate) fn child(&self, name: &str) -> Option<&[SExpr]> {
        self.items()?.iter().find_map(|item| {
            let items = item.items()?;
            (items.first()?.atom()? == name).then_some(items)
        })
    }
}

/// Write a KiCad quoted string with the escapes its reader accepts.
pub(crate) fn write_quoted(output: &mut String, value: &str) {
    output.push('"');
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            other => output.push(other),
        }
    }
    output.push('"');
}

#[derive(Debug, PartialEq)]
enum Token {
    Open,
    Close,
    Atom(String),
    Quoted(String),
}

fn parse_document(input: &str) -> Result<SExpr, ParseError> {
    let tokens = tokenize(input)?;
    if tokens.is_empty() {
        return Err(ParseError::Syntax("empty document".to_string()));
    }

    let mut index = 0;
    let expression = parse_expression(&tokens, &mut index)?;
    if index != tokens.len() {
        return Err(ParseError::Syntax(
            "trailing tokens after the top-level expression".to_string(),
        ));
    }
    Ok(expression)
}

fn parse_expression(tokens: &[Token], index: &mut usize) -> Result<SExpr, ParseError> {
    match tokens.get(*index) {
        Some(Token::Open) => {
            *index += 1;
            let mut items = Vec::new();
            loop {
                match tokens.get(*index) {
                    Some(Token::Close) => {
                        *index += 1;
                        return Ok(SExpr::List(items));
                    }
                    Some(_) => items.push(parse_expression(tokens, index)?),
                    None => return Err(ParseError::Syntax("unclosed list".to_string())),
                }
            }
        }
        Some(Token::Atom(value)) => {
            *index += 1;
            Ok(SExpr::Atom(value.clone()))
        }
        Some(Token::Quoted(value)) => {
            *index += 1;
            Ok(SExpr::Quoted(value.clone()))
        }
        Some(Token::Close) => Err(ParseError::Syntax("unexpected ')'".to_string())),
        None => Err(ParseError::Syntax("unexpected end of document".to_string())),
    }
}

fn tokenize(input: &str) -> Result<Vec<Token>, ParseError> {
    let mut tokens = Vec::new();
    let mut chars = input.chars().peekable();

    while let Some(character) = chars.next() {
        match character {
            '(' => tokens.push(Token::Open),
            ')' => tokens.push(Token::Close),
            character if character.is_whitespace() => {}
            '"' => tokens.push(Token::Quoted(read_string(&mut chars)?)),
            character => {
                let mut atom = String::from(character);
                while let Some(&next) = chars.peek() {
                    if next.is_whitespace() || matches!(next, '(' | ')' | '"') {
                        break;
                    }
                    atom.push(next);
                    chars.next();
                }
                tokens.push(Token::Atom(atom));
            }
        }
    }

    Ok(tokens)
}

fn read_string(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Result<String, ParseError> {
    let mut value = String::new();

    loop {
        match chars.next() {
            Some('"') => return Ok(value),
            Some('\\') => match chars.next() {
                Some('n') => value.push('\n'),
                Some('t') => value.push('\t'),
                Some('r') => value.push('\r'),
                Some(other) => value.push(other),
                None => {
                    return Err(ParseError::Syntax(
                        "unterminated escape sequence in string".to_string(),
                    ));
                }
            },
            Some(other) => value.push(other),
            None => return Err(ParseError::Syntax("unterminated string".to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ParseError, Token, parse_symbol_library, tokenize};
    use core::symbol::{PinDirection, PinType};
    use core::symbol_library::SymbolLibrarySource;

    fn fixture(body: &str) -> String {
        format!("(kicad_symbol_lib (version 20231120) (generator kicad_symbol_editor) {body})")
    }

    fn parse_fixture(body: &str) -> core::SymbolLibrary {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("Device.kicad_sym");
        std::fs::write(&path, fixture(body)).expect("write fixture");
        parse_symbol_library(&path).expect("parse fixture")
    }

    #[test]
    fn tokenizer_handles_atoms_strings_and_nesting() {
        let tokens = tokenize(r#"(a "b c" (d 1))"#).expect("tokenize");

        assert_eq!(
            tokens,
            vec![
                Token::Open,
                Token::Atom("a".to_string()),
                Token::Quoted("b c".to_string()),
                Token::Open,
                Token::Atom("d".to_string()),
                Token::Atom("1".to_string()),
                Token::Close,
                Token::Close,
            ]
        );
    }

    #[test]
    fn tokenizer_rejects_unterminated_string() {
        let error = tokenize("(a \"b)").expect_err("unterminated string must fail");

        assert!(matches!(error, ParseError::Syntax(_)));
    }

    #[test]
    fn missing_file_is_io_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let error = parse_symbol_library(dir.path().join("missing.kicad_sym"))
            .expect_err("missing file must fail");

        assert!(matches!(error, ParseError::Io(_)));
    }

    #[test]
    fn malformed_document_is_syntax_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("Broken.kicad_sym");
        std::fs::write(&path, "(kicad_symbol_lib (symbol \"R\"").expect("write fixture");

        let error = parse_symbol_library(&path).expect_err("unclosed list must fail");

        assert!(matches!(error, ParseError::Syntax(_)));
    }

    #[test]
    fn minimal_library_maps_name_source_and_symbol() {
        let library = parse_fixture(
            r#"(symbol "Device:R" (symbol "R_1_1" (pin passive line (name "~") (number "1"))))"#,
        );

        assert_eq!(library.name, "Device");
        match &library.source {
            SymbolLibrarySource::KiCad { path } => {
                assert!(path.ends_with("Device.kicad_sym"));
            }
            other => panic!("expected KiCad source, got {other:?}"),
        }
        assert_eq!(library.symbols.len(), 1);
        assert_eq!(library.symbols[0].name, "Device:R");
        assert_eq!(library.symbols[0].library, "Device");
    }

    #[test]
    fn multiple_symbols_get_distinct_ids() {
        let library = parse_fixture(
            r#"(symbol "Device:R" (pin passive line (name "~") (number "1")))
               (symbol "Device:C" (pin passive line (name "~") (number "1")))"#,
        );

        assert_eq!(library.symbols.len(), 2);
        assert_ne!(library.symbols[0].id, library.symbols[1].id);
    }

    #[test]
    fn pins_keep_name_number_and_electrical_type() {
        let library = parse_fixture(
            r#"(symbol "Device:U" (symbol "U_1_1"
                 (pin input line (name "IN") (number "1"))
                 (pin power_in line (name "VCC") (number "2"))))"#,
        );

        let pins = &library.symbols[0].pins;
        assert_eq!(pins.len(), 2);
        assert_eq!(pins[0].number, "1");
        assert_eq!(pins[0].name, "IN");
        assert!(matches!(pins[0].electrical_type, PinType::Input));
        assert_eq!(pins[1].number, "2");
        assert_eq!(pins[1].name, "VCC");
        assert!(matches!(pins[1].electrical_type, PinType::Power));
        assert_ne!(pins[0].id, pins[1].id);
    }

    #[test]
    fn pins_keep_position_and_direction() {
        let library = parse_fixture(
            r#"(symbol "Device:U" (symbol "U_1_1"
                 (pin input line (at 2.54 3.81 180) (name "IN") (number "1"))
                 (pin power_in line (at 0 -5.08 90) (name "VCC") (number "2"))))"#,
        );

        let pins = &library.symbols[0].pins;
        assert_eq!(pins[0].position.x, 2.54);
        assert_eq!(pins[0].position.y, 3.81);
        assert_eq!(pins[0].position.angle, 180.0);
        assert!(matches!(pins[0].direction, PinDirection::In));
        assert_eq!(pins[1].position.x, 0.0);
        assert_eq!(pins[1].position.y, -5.08);
        assert_eq!(pins[1].position.angle, 90.0);
        assert!(matches!(pins[1].direction, PinDirection::Unspecified));
    }

    #[test]
    fn pin_without_position_defaults_to_origin() {
        let library =
            parse_fixture(r#"(symbol "Device:R" (pin passive line (name "~") (number "1")))"#);

        let pin = &library.symbols[0].pins[0];
        assert_eq!(pin.position.x, 0.0);
        assert_eq!(pin.position.y, 0.0);
        assert_eq!(pin.position.angle, 0.0);
        assert!(matches!(pin.direction, PinDirection::Unspecified));
    }

    #[test]
    fn free_and_no_connect_types_map_exactly() {
        let library = parse_fixture(
            r#"(symbol "Device:U"
                 (pin free line (name "F") (number "1"))
                 (pin no_connect line (name "NC") (number "2")))"#,
        );

        let pins = &library.symbols[0].pins;
        assert!(matches!(pins[0].electrical_type, PinType::Free));
        assert!(matches!(pins[1].electrical_type, PinType::NoConnect));
    }

    #[test]
    fn parsing_is_deterministic() {
        let body = r#"(symbol "Device:R" (symbol "R_1_1"
            (pin passive line (name "~") (number "1"))))"#;

        let first = parse_fixture(body);
        let second = parse_fixture(body);

        assert_eq!(first.id, second.id);
        assert_eq!(first.symbols[0].id, second.symbols[0].id);
        assert_eq!(first.symbols[0].pins[0].id, second.symbols[0].pins[0].id);
    }

    #[test]
    fn unknown_electrical_type_is_unspecified() {
        let library =
            parse_fixture(r#"(symbol "Device:R" (pin mystery line (name "N") (number "1")))"#);

        assert!(matches!(library.symbols[0].pins[0].electrical_type, PinType::Unspecified));
    }

    #[test]
    fn symbol_arcs_text_and_pin_styles_keep_graphics_and_context() {
        use core::symbol::{PinGraphic, SymbolFill, SymbolGraphic};

        let library = parse_fixture(
            r#"(symbol "Device:U"
                 (symbol "U_1_1"
                   (arc (start 1 0) (mid 0 1) (end -1 0)
                     (stroke (width 0.254) (type default)) (fill (type background)))
                   (text "CLK" (at 2 3 900)
                     (effects (font (size 1.27 1.27)) (justify left bottom)))
                   (text "HIDDEN" (at 0 0 0)
                     (effects (font (size 1.27 1.27)) hide))
                   (rectangle (start -1 -1) (end 1 1))
                   (polyline (pts (xy -1 0) (xy 1 0)))
                   (pin input inverted_clock (at -5.08 0 0) (length 2.54)
                     (name "CLK") (number "1"))
                   (pin output clock (at 5.08 0 180)
                     (name "Q") (number "2"))
                   (pin input input_low (at 0 5.08 270)
                     (name "A") (number "3")))
                 (symbol "U_0_1"
                   (rectangle (start -2 -2) (end 2 2))))"#,
        );
        let symbol = &library.symbols[0];

        let arc = symbol
            .graphics
            .iter()
            .find_map(|graphic| match graphic {
                SymbolGraphic::Arc { start, mid, end, style } => Some((*start, *mid, *end, *style)),
                _ => None,
            })
            .expect("arc graphic");
        assert_eq!(arc.0, core::Point::new(1.0, 0.0));
        assert_eq!(arc.1, core::Point::new(0.0, 1.0));
        assert_eq!(arc.2, core::Point::new(-1.0, 0.0));
        assert!((arc.3.stroke_width - 0.254).abs() < 1e-9);
        assert_eq!(arc.3.fill, SymbolFill::Background);
        assert_eq!(arc.3.unit, 1);
        assert_eq!(arc.3.body_style, 1);

        let text = symbol
            .graphics
            .iter()
            .find_map(|graphic| match graphic {
                SymbolGraphic::Text {
                    text,
                    position,
                    rotation,
                    justify_left,
                    justify_bottom,
                    hidden,
                    ..
                } if text == "CLK" => {
                    Some((*position, *rotation, *justify_left, *justify_bottom, *hidden))
                }
                _ => None,
            })
            .expect("text graphic");
        assert_eq!(text.0, core::Point::new(2.0, 3.0));
        assert_eq!(text.1, 90.0);
        assert!(text.2 && text.3);
        assert!(!text.4);
        assert!(symbol.graphics.iter().any(|graphic| matches!(
            graphic,
            SymbolGraphic::Text { text, hidden: true, .. } if text == "HIDDEN"
        )));

        assert!(
            symbol.graphics.iter().any(|graphic| matches!(
                graphic,
                SymbolGraphic::Rectangle { style, .. } if style.unit == 0
            )),
            "common sub-symbol graphics apply to every unit"
        );
        assert!(
            symbol.graphics.iter().any(|graphic| matches!(
                graphic,
                SymbolGraphic::Rectangle { style, .. } if style.unit == 1
            )),
            "unit 1 sub-symbol graphics keep their unit"
        );
        assert_eq!(symbol.pins.len(), 3);
        assert_eq!(symbol.pins[0].graphic, PinGraphic::InvertedClock);
        assert_eq!(symbol.pins[1].graphic, PinGraphic::Clock);
        assert_eq!(symbol.pins[2].graphic, PinGraphic::InputLow);
        assert_eq!(symbol.pins[0].unit, 1);
    }

    #[test]
    fn derived_symbols_inherit_pins_graphics_and_flags_but_keep_own_properties() {
        let library = parse_fixture(
            r#"(symbol "74LS05"
                 (pin_numbers (hide yes))
                 (property "Value" "74LS05")
                 (symbol "74LS05_1_1"
                   (rectangle (start -1 -1) (end 1 1))
                   (pin input line (at -5 0 0) (name "A") (number "1"))
                   (pin open_collector line (at 5 0 180) (name "Y") (number "2"))))
               (symbol "74LS06"
                 (extends "74LS05")
                 (property "Value" "74LS06")
                 (property "Datasheet" "http://example.test/74LS06"))
               (symbol "74LS06N" (extends "74LS06"))"#,
        );

        assert_eq!(library.symbols.len(), 3);
        let derived = library.symbols.iter().find(|s| s.name == "74LS06").expect("74LS06");
        assert_eq!(derived.pins.len(), 2);
        assert_eq!(derived.graphics.len(), 1);
        assert!(!derived.pin_numbers_visible);
        assert_eq!(derived.properties.iter().filter(|p| p.name == "Value").count(), 1);
        assert_eq!(
            derived.properties.iter().find(|p| p.name == "Value").map(|p| p.value.as_str()),
            Some("74LS06")
        );
        let grandchild = library.symbols.iter().find(|s| s.name == "74LS06N").expect("74LS06N");
        assert_eq!(grandchild.pins.len(), 2);
        assert_eq!(grandchild.graphics.len(), 1);
        assert_eq!(
            grandchild.properties.iter().find(|p| p.name == "Datasheet").map(|p| p.value.as_str()),
            Some("http://example.test/74LS06")
        );
        assert_ne!(derived.id, grandchild.id);
        assert_ne!(derived.pins[0].id, grandchild.pins[0].id);
    }

    #[test]
    fn new_hide_syntax_alternates_power_out_and_global_power_parse() {
        use core::symbol::{PinAlternate, PinType};

        let library = parse_fixture(
            r#"(symbol "Test:IC"
                 (power global)
                 (pin_names (offset 0) (hide yes))
                 (pin_numbers (hide yes))
                 (symbol "IC_1_1"
                   (pin power_out line (at 0 0 0) hide
                     (name "VDD") (number "1")
                     (alternate "ALT" input line))
                   (pin power_in line (at 2 0 180) (name "GND") (number "2"))))"#,
        );
        let symbol = &library.symbols[0];
        assert!(symbol.power);
        assert!(symbol.power_global);
        assert!(!symbol.pin_names_visible);
        assert!(!symbol.pin_numbers_visible);
        assert!(!symbol.pins[0].visible);
        assert!(matches!(symbol.pins[0].electrical_type, PinType::PowerOut));
        assert!(matches!(symbol.pins[1].electrical_type, PinType::Power));
        assert_eq!(
            symbol.pins[0].alternates,
            vec![PinAlternate { name: "ALT".to_string(), electrical_type: PinType::Input }]
        );
    }

    #[test]
    fn write_symbol_library_round_trips_edited_fields_and_pins() {
        let directory = tempfile::tempdir().expect("temp dir");
        let source_path = directory.path().join("Device.kicad_sym");
        std::fs::write(
            &source_path,
            fixture(
                r#"(symbol "R" (property "Reference" "R") (property "Value" "10k")
                     (symbol "R_1_1" (pin passive line (at -3 0 0) (length 2) (name "~") (number "1"))))"#,
            ),
        )
        .expect("write fixture");
        let mut library = parse_symbol_library(&source_path).expect("parse fixture");
        let symbol = &mut library.symbols[0];
        symbol.properties.iter_mut().find(|item| item.name == "Value").expect("Value").value =
            "22k".to_string();
        symbol.pins[0].position.x = -5.08;
        symbol.pins[0].alternates = vec![core::symbol::PinAlternate {
            name: "ALT".to_string(),
            electrical_type: core::PinType::Input,
        }];
        symbol.pin_numbers_visible = false;
        let mut second = symbol.clone();
        second.id = uuid::Uuid::new_v4();
        second.name = "R2".to_string();
        second.pins.clear();
        second.pins.push(core::symbol::Pin {
            id: uuid::Uuid::new_v4(),
            number: "2".to_string(),
            name: "B".to_string(),
            ..core::symbol::Pin::default()
        });
        library.symbols.push(second);

        let target = directory.path().join("Saved.kicad_sym");
        super::save_symbol_library(&target, &library, &["R".to_string(), "R2".to_string()], &[])
            .expect("save library");
        let saved = parse_symbol_library(&target).expect("parse saved library");
        let saved_r = saved.symbols.iter().find(|item| item.name == "R").expect("R");
        assert!(!saved_r.pin_numbers_visible);
        assert_eq!(
            saved_r
                .properties
                .iter()
                .find(|item| item.name == "Value")
                .map(|item| item.value.as_str()),
            Some("22k")
        );
        assert_eq!(saved_r.pins.len(), 1);
        assert_eq!(saved_r.pins[0].position.x, -5.08);
        assert_eq!(
            saved_r.pins[0].alternates,
            vec![core::symbol::PinAlternate {
                name: "ALT".to_string(),
                electrical_type: core::PinType::Input,
            }]
        );
        let saved_r2 = saved.symbols.iter().find(|item| item.name == "R2").expect("R2");
        assert_eq!(saved_r2.pins.len(), 1);
        assert_eq!(saved_r2.pins[0].number, "2");
    }

    #[test]
    fn write_symbol_library_with_source_preserves_unchanged_nodes() {
        let directory = tempfile::tempdir().expect("temp dir");
        let source_path = directory.path().join("Device.kicad_sym");
        let source = r#"(kicad_symbol_lib (version 20231120) (generator kicad_symbol_editor)
          (future_node (value 1))
          (symbol "A" (property "Value" "1k") (custom_flag yes)
            (symbol "A_1_1" (pin passive line (at 0 0 0) (length 2) (name "~") (number "1"))))
          (symbol "B" (property "Value" "2k")
            (embedded_fonts yes)
            (symbol "B_1_1" (pin passive line (at 0 0 0) (length 2) (name "~") (number "1"))))
          (symbol "C" (property "Value" "3k"))
          )"#;
        std::fs::write(&source_path, source).expect("write fixture");
        let mut library = parse_symbol_library(&source_path).expect("parse fixture");
        library
            .symbols
            .iter_mut()
            .find(|item| item.name == "A")
            .expect("A")
            .properties
            .iter_mut()
            .find(|item| item.name == "Value")
            .expect("Value")
            .value = "4k7".to_string();
        library.symbols.retain(|item| item.name != "C");

        let text = super::write_symbol_library_with_source(
            &library,
            source,
            &["A".to_string(), "New".to_string()],
            &["C".to_string()],
        )
        .expect("write source");
        assert!(text.contains("(future_node (value 1))"));
        assert!(text.contains("(embedded_fonts yes)"), "{text}");
        assert!(text.contains("\"4k7\""), "{text}");
        assert!(!text.contains("(custom_flag yes)"), "{text}");
        assert!(!text.contains("(symbol \"C\""), "{text}");
        assert!(!text.contains("\"3k\""), "{text}");
    }

    #[test]
    fn save_symbol_library_writes_backup_and_drops_removed_symbols() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path = directory.path().join("Device.kicad_sym");
        let source = fixture(
            r#"(symbol "Keep" (property "Value" "1k")) (symbol "Drop" (property "Value" "2k"))"#,
        );
        std::fs::write(&path, &source).expect("write fixture");
        let mut library = parse_symbol_library(&path).expect("parse fixture");
        library.symbols.retain(|item| item.name != "Drop");
        super::save_symbol_library(&path, &library, &[], &["Drop".to_string()])
            .expect("save library");

        let backup = directory.path().join("Device.kicad_sym.bak");
        assert_eq!(std::fs::read_to_string(backup).expect("backup"), source);
        let saved = parse_symbol_library(&path).expect("parse saved");
        assert_eq!(saved.symbols.len(), 1);
        assert_eq!(saved.symbols[0].name, "Keep");
    }

    #[test]
    fn embedded_symbol_files_parse_write_and_survive_source_rewrite() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path = directory.path().join("Device.kicad_sym");
        std::fs::write(
            &path,
            fixture(
                r#"(symbol "Sensor" (property "Reference" "U") (property "Value" "Sensor")
                     (embedded_files (file "model.lib" (type "text/plain") (data "Km1kZWwK")))
                     (symbol "Sensor_1_1" (pin passive line (at 0 0 0) (length 2) (name "~") (number "1"))))"#,
            ),
        )
        .expect("write fixture");
        let mut library = parse_symbol_library(&path).expect("parse");
        let symbol = &mut library.symbols[0];
        assert_eq!(
            symbol.embedded_files,
            vec![core::symbol::SymbolEmbeddedFile {
                name: "model.lib".to_string(),
                file_type: "text/plain".to_string(),
                data: "Km1kZWwK".to_string(),
            }]
        );
        symbol.embedded_files.push(core::symbol::SymbolEmbeddedFile {
            name: "chart.png".to_string(),
            file_type: "image/png".to_string(),
            data: "iVBORw0KGgo=".to_string(),
        });
        let source = std::fs::read_to_string(&path).expect("read fixture");
        let text = super::write_symbol_library_with_source(
            &library,
            &source,
            &["Sensor".to_string()],
            &[],
        )
        .expect("write source");
        assert!(text.contains("(embedded_files"), "{text}");
        assert!(text.contains(r#"(file "chart.png" (type "image/png")"#), "{text}");
        std::fs::write(&path, &text).expect("write saved");
        let reparsed = parse_symbol_library(&path).expect("reparse");
        assert_eq!(reparsed.symbols[0].embedded_files.len(), 2);
        assert_eq!(reparsed.symbols[0].embedded_files[1].name, "chart.png");
        assert_eq!(reparsed.symbols[0].embedded_files[1].data, "iVBORw0KGgo=");
    }

    #[test]
    fn derived_symbol_extends_round_trip_keeps_relationship() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path = directory.path().join("Device.kicad_sym");
        std::fs::write(
            &path,
            fixture(
                r#"(symbol "Base" (property "Reference" "U") (property "Value" "Base")
                     (symbol "Base_1_1"
                       (pin passive line (at -5.08 0 0) (length 2.54) (name "IN") (number "1"))))
                   (symbol "Variant" (extends "Base")
                     (property "Reference" "U") (property "Value" "Variant"))"#,
            ),
        )
        .expect("write fixture");
        let extends = super::symbol_extends(&path).expect("read extends");
        assert_eq!(extends.get("Variant").map(String::as_str), Some("Base"));
        let mut library = parse_symbol_library(&path).expect("parse");
        let variant =
            library.symbols.iter().find(|symbol| symbol.name == "Variant").expect("variant");
        assert_eq!(variant.pins.len(), 1);
        assert_eq!(variant.pins[0].name, "IN");
        let variant =
            library.symbols.iter_mut().find(|symbol| symbol.name == "Variant").expect("variant");
        variant
            .properties
            .iter_mut()
            .find(|property| property.name == "Value")
            .expect("Value")
            .value = "Variant2".to_string();
        super::save_symbol_library_with_extends(
            &path,
            &library,
            &["Variant".to_string()],
            &[],
            &extends,
        )
        .expect("save library");
        let saved = std::fs::read_to_string(&path).expect("read saved");
        assert!(saved.contains("(extends \"Base\")"), "{saved}");
        assert!(
            !saved.contains("Variant_1_1"),
            "derived symbol should not duplicate pins: {saved}"
        );
        let reloaded = parse_symbol_library(&path).expect("reload");
        let variant =
            reloaded.symbols.iter().find(|symbol| symbol.name == "Variant").expect("variant");
        assert_eq!(variant.pins.len(), 1);
        assert_eq!(
            variant
                .properties
                .iter()
                .find(|property| property.name == "Value")
                .map(|p| p.value.as_str()),
            Some("Variant2")
        );
        let extends = super::symbol_extends(&path).expect("reload extends");
        assert_eq!(extends.get("Variant").map(String::as_str), Some("Base"));
    }
}
