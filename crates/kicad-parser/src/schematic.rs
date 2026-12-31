//! Import and export for the supported subset of KiCad `.kicad_sch` files.
//!
//! KaiCad's schematic model covers placed components, wires, buses, bus
//! entries, labels, junctions, no-connects, sheet symbols and sheet graphics
//! including text boxes, Bezier curves and embedded PNG images. Constructs
//! with no model field — tables and instance paths — are retained as opaque
//! source data and re-emitted on export. Bus aliases, buses, bus entries, directive labels and rule areas
//! are parsed into typed data for expansion, unfolding, class assignment and
//! electrical rule checks.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use core::component::{
    Component, ComponentMirror, ComponentPin, ComponentPlacement, ComponentProperty,
    ComponentPropertyPlacement, DEFAULT_PROPERTY_FONT_SIZE, SymbolInstanceReference,
};
use core::sheet::{
    Bus, BusAlias, BusEntry, BusPoint, DirectiveField, DirectiveLabel, Junction, Label,
    LabelPosition, LabelType, NoConnect, RuleArea, Sheet, SheetGraphic, SheetInstancePage,
    SheetPin, Wire, WirePoint,
};
use core::{Point, PreservedNode, SourceDocument, Symbol};
use uuid::Uuid;

use super::{ParseError, SExpr, parse_document, write_quoted};

/// A KaiCad schematic imported from KiCad, plus conversion warnings.
#[derive(Debug, Clone)]
pub struct SchematicImport {
    /// Imported schematic data. The first sheet is the root sheet.
    pub data: core::project::SchematicData,
    /// Deterministic messages describing constructs retained opaquely.
    pub warnings: Vec<String>,
}

/// Title-block text and paper size stored at the top level of a schematic file.
///
/// The preserved source nodes remain the storage for these values so unknown
/// title-block data and formatting survive round trips.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchematicTitleBlock {
    /// KiCad paper name such as `A4`, `A3`, `USLetter` or `USLegal`.
    pub paper: String,
    /// Whether the page is in portrait orientation.
    pub portrait: bool,
    /// Drawing sheet title.
    pub title: String,
    /// Drawing sheet date text.
    pub date: String,
    /// Drawing sheet revision text.
    pub revision: String,
    /// Drawing sheet company text.
    pub company: String,
    /// Comment lines 1 through 9 in order; empty strings are omitted on write.
    pub comments: Vec<String>,
}

impl Default for SchematicTitleBlock {
    fn default() -> Self {
        Self {
            paper: "A4".to_string(),
            portrait: false,
            title: String::new(),
            date: String::new(),
            revision: String::new(),
            company: String::new(),
            comments: Vec::new(),
        }
    }
}

/// Landscape page size in millimetres for a KiCad paper name.
///
/// Names and dimensions follow KiCad's `PAGE_INFO::standardPageSizes` table.
/// `portrait` swaps width and height.
pub fn paper_size_mm(paper: &str, portrait: bool) -> Option<(f64, f64)> {
    let (width, height) = match paper {
        "A5" => (210.0, 148.0),
        "A4" => (297.0, 210.0),
        "A3" => (420.0, 297.0),
        "A2" => (594.0, 420.0),
        "A1" => (841.0, 594.0),
        "A0" => (1189.0, 841.0),
        "A" | "USLetter" => (279.4, 215.9),
        "B" | "USLedger" => (431.8, 279.4),
        "C" => (558.8, 431.8),
        "D" => (863.6, 558.8),
        "E" => (1117.6, 863.6),
        "USLegal" => (355.6, 215.9),
        _ => return None,
    };
    if portrait { Some((height, width)) } else { Some((width, height)) }
}

/// Read the paper size and title block from a preserved schematic source.
///
/// Missing or malformed nodes yield defaults: A4 landscape and empty text.
pub fn read_title_block(source: Option<&SourceDocument>) -> SchematicTitleBlock {
    let mut block = SchematicTitleBlock::default();
    let Some(source) = source else {
        return block;
    };
    if let Some(node) = source.preserved.iter().find(|node| node.head == "paper")
        && let Ok(expression) = parse_document(&node.source)
        && let Some(items) = expression.items()
    {
        if let Some(paper) = items.get(1).and_then(SExpr::atom) {
            block.paper = paper.to_string();
        }
        block.portrait =
            items.iter().skip(2).filter_map(SExpr::atom).any(|flag| flag == "portrait");
    }
    if let Some(node) = source.preserved.iter().find(|node| node.head == "title_block")
        && let Ok(expression) = parse_document(&node.source)
        && let Some(items) = expression.items()
    {
        for child in items.iter().skip(1) {
            let Some(child_items) = child.items() else {
                continue;
            };
            let Some(head) = child_items.first().and_then(SExpr::atom) else {
                continue;
            };
            match head {
                "title" => {
                    if let Some(value) = child_items.get(1).and_then(SExpr::atom) {
                        block.title = value.to_string();
                    }
                }
                "date" => {
                    if let Some(value) = child_items.get(1).and_then(SExpr::atom) {
                        block.date = value.to_string();
                    }
                }
                "rev" => {
                    if let Some(value) = child_items.get(1).and_then(SExpr::atom) {
                        block.revision = value.to_string();
                    }
                }
                "company" => {
                    if let Some(value) = child_items.get(1).and_then(SExpr::atom) {
                        block.company = value.to_string();
                    }
                }
                "comment" => {
                    let index = child_items
                        .get(1)
                        .and_then(SExpr::atom)
                        .and_then(|value| value.parse::<usize>().ok());
                    let value = child_items.get(2).and_then(SExpr::atom);
                    if let (Some(index), Some(value)) = (index, value)
                        && (1..=9).contains(&index)
                    {
                        if block.comments.len() < index {
                            block.comments.resize(index, String::new());
                        }
                        block.comments[index - 1] = value.to_string();
                    }
                }
                _ => {}
            }
        }
    }
    block
}

/// Write paper size and title block back into a schematic source.
///
/// Unsupported paper names return [`ParseError::Unsupported`]. Existing
/// comments stay in `block.comments`; other preserved constructs are not
/// changed.
pub fn write_title_block(
    source: &mut Option<SourceDocument>,
    block: &SchematicTitleBlock,
) -> Result<(), ParseError> {
    if paper_size_mm(&block.paper, block.portrait).is_none() {
        return Err(ParseError::Unsupported(format!("unsupported paper size '{}'", block.paper)));
    }
    let source = source.get_or_insert_with(|| SourceDocument::new("kicad_sch"));
    let paper_source = if block.portrait {
        format!("(paper {} portrait)", quote(&block.paper))
    } else {
        format!("(paper {})", quote(&block.paper))
    };
    upsert_preserved(source, "paper", paper_source);
    let mut title_source = String::from("(title_block");
    for (head, value) in [
        ("title", &block.title),
        ("date", &block.date),
        ("rev", &block.revision),
        ("company", &block.company),
    ] {
        if !value.is_empty() {
            title_source.push_str(&format!(" ({head} {})", quote(value)));
        }
    }
    for (index, comment) in block.comments.iter().enumerate() {
        if !comment.is_empty() {
            title_source.push_str(&format!(" (comment {} {})", index + 1, quote(comment)));
        }
    }
    title_source.push(')');
    upsert_preserved(source, "title_block", title_source);
    Ok(())
}

fn upsert_preserved(source: &mut SourceDocument, head: &str, text: String) {
    if let Some(node) = source.preserved.iter_mut().find(|node| node.head == head) {
        node.source = text;
    } else {
        source.preserved.push(PreservedNode { head: head.to_string(), source: text });
    }
}

/// Parse `.kicad_sch` source into schematic data and conversion warnings.
pub fn parse_schematic(input: &str) -> Result<SchematicImport, ParseError> {
    let root = parse_document(input)?;
    let items =
        root.items().ok_or_else(|| ParseError::Syntax("expected a top-level list".to_string()))?;
    match items.first().and_then(SExpr::atom) {
        Some("kicad_sch") => {}
        Some(other) => {
            return Err(ParseError::Unsupported(format!(
                "expected a kicad_sch document, found '{other}'"
            )));
        }
        None => return Err(ParseError::Syntax("empty top-level list".to_string())),
    }

    let mut warnings = Warnings::default();
    let mut source = SourceDocument {
        format: "kicad_sch".to_string(),
        version: child_atom(&root, "version"),
        generator: child_atom(&root, "generator"),
        uuid: parse_uuid(&root),
        preserved: Vec::new(),
    };
    let root_id =
        source.uuid.unwrap_or_else(|| Uuid::new_v5(&Uuid::NAMESPACE_OID, input.as_bytes()));
    let mut root_sheet = Sheet { id: root_id, name: "Root".to_string(), ..Sheet::default() };
    let mut components = Vec::new();
    let mut symbols = Vec::<Symbol>::new();
    let mut sheets = Vec::new();
    let mut component_index = 0usize;

    for item in items.iter().skip(1) {
        match item.head() {
            Some("symbol") => {
                let component = parse_component(item, component_index, &mut warnings)?;
                component_index += 1;
                root_sheet.components.push(component.id);
                components.push(component);
            }
            Some("wire") => root_sheet.wires.push(parse_wire(item, &mut warnings)?),
            Some("bus") => root_sheet.buses.push(parse_bus(item, &mut warnings)?),
            Some("bus_alias") => root_sheet.bus_aliases.push(parse_bus_alias(item)?),
            Some("bus_entry") => root_sheet.bus_entries.push(parse_bus_entry(item)?),
            Some("directive_label" | "netclass_flag") => {
                root_sheet.directive_labels.push(parse_directive_label(item)?);
            }
            Some("rule_area") => root_sheet.rule_areas.push(parse_rule_area(item)?),
            Some("group") => root_sheet.groups.push(parse_sheet_group(item)?),
            Some(
                head @ ("polyline" | "bezier" | "rectangle" | "circle" | "arc" | "text"
                | "text_box" | "image" | "table"),
            ) => {
                root_sheet.graphics.push(parse_sheet_graphic(item, head)?);
            }
            Some("junction") => root_sheet.junctions.push(parse_junction(item)?),
            Some("no_connect") => root_sheet.no_connects.push(parse_no_connect(item)?),
            Some(head @ ("label" | "global_label" | "hierarchical_label")) => {
                root_sheet.labels.push(parse_label(item, head)?);
            }
            Some("sheet") => {
                let sheet = parse_sheet(item, root_id)?;
                root_sheet.children.push(sheet.id);
                sheets.push(sheet);
            }
            Some("version" | "generator" | "uuid") => {}
            Some("lib_symbols") => {
                parse_lib_symbols(item, &mut symbols, &mut warnings);
                source.preserved.push(preserved_node(item).expect("item has a head"));
            }
            Some(
                "paper" | "title_block" | "sheet_instances" | "symbol_instances" | "embedded_fonts",
            ) => {
                source.preserved.push(preserved_node(item).expect("item has a head"));
            }
            Some(head) => {
                warnings.preserved(head);
                if let Some(node) = preserved_node(item) {
                    source.preserved.push(node);
                }
            }
            None => {}
        }
    }

    sheets.insert(0, root_sheet);
    let data = core::project::SchematicData {
        sheets,
        symbols,
        nets: Vec::new(),
        components,
        source: Some(source),
    };
    Ok(SchematicImport { data, warnings: warnings.finish() })
}

/// Read and parse a `.kicad_sch` file.
pub fn load_schematic(path: impl AsRef<Path>) -> Result<SchematicImport, ParseError> {
    let path = path.as_ref();
    let document = std::fs::read_to_string(path)?;
    parse_schematic(&document)
}

/// Serialize schematic data as a KiCad `.kicad_sch` document.
pub fn write_schematic(data: &core::project::SchematicData) -> Result<String, ParseError> {
    let root = data
        .sheets
        .iter()
        .find(|sheet| sheet.parent.is_none())
        .or_else(|| data.sheets.first())
        .ok_or_else(|| ParseError::Unsupported("schematic has no root sheet".to_string()))?;
    let source = data.source.as_ref();
    let version = source.and_then(|source| source.version.as_deref()).unwrap_or("20231120");
    let generator = source.and_then(|source| source.generator.as_deref()).unwrap_or("kaicad");
    let preserved = source.map(|source| source.preserved.as_slice()).unwrap_or_default();

    let mut output = String::new();
    let _ = write!(output, "(kicad_sch (version {version}) (generator ");
    write_quoted(&mut output, generator);
    output.push_str(")\n");

    let root_uuid = source.and_then(|source| source.uuid).unwrap_or(root.id);
    if !has_head(preserved, "uuid") {
        let _ = writeln!(output, "  (uuid {})", quote(&root_uuid.to_string()));
    }
    for head in ["paper", "title_block"] {
        write_preserved(&mut output, preserved, head, 2);
    }
    write_lib_symbols(&mut output, preserved, &data.symbols)?;
    for alias in &root.bus_aliases {
        write_bus_alias(&mut output, alias);
    }

    for wire in &root.wires {
        write_wire(&mut output, wire);
    }
    for bus in &root.buses {
        write_bus(&mut output, bus);
    }
    for entry in &root.bus_entries {
        write_bus_entry(&mut output, entry);
    }
    for directive in &root.directive_labels {
        write_directive_label(&mut output, directive);
    }
    for area in &root.rule_areas {
        write_rule_area(&mut output, area);
    }
    for graphic in &root.graphics {
        write_sheet_graphic(&mut output, graphic);
    }
    for junction in &root.junctions {
        write_junction(&mut output, junction);
    }
    for no_connect in &root.no_connects {
        write_no_connect(&mut output, no_connect);
    }
    for label in &root.labels {
        write_label(&mut output, label);
    }
    for component in data.components.iter().filter(|component| {
        root.components.contains(&component.id)
            || !data.sheets.iter().any(|sheet| sheet.components.contains(&component.id))
    }) {
        write_component(&mut output, component)?;
    }
    for sheet in data.sheets.iter().filter(|sheet| sheet.parent == Some(root.id)) {
        write_sheet(&mut output, sheet, data);
    }
    for group in &root.groups {
        write_sheet_group(&mut output, group);
    }

    for head in ["sheet_instances", "symbol_instances", "embedded_fonts"] {
        if head == "symbol_instances" {
            for node in preserved.iter().filter(|node| node.head == head) {
                write_symbol_instances_node(&mut output, &node.source, &data.components)?;
            }
        } else {
            write_preserved(&mut output, preserved, head, 2);
        }
    }
    if !has_head(preserved, "sheet_instances") {
        write_sheet_instances(&mut output, data);
    }
    for node in preserved {
        if !matches!(
            node.head.as_str(),
            "paper"
                | "title_block"
                | "lib_symbols"
                | "uuid"
                | "sheet_instances"
                | "symbol_instances"
                | "embedded_fonts"
                | "version"
                | "generator"
        ) {
            write_node(&mut output, &node.source, 2);
        }
    }
    output.push_str(")\n");
    Ok(output)
}

/// Load a root schematic and recursively merge its child sheet files.
pub fn load_schematic_hierarchy(path: impl AsRef<Path>) -> Result<SchematicImport, ParseError> {
    super::project::load_schematic_hierarchy(path)
}

/// Write a schematic to `path`, creating parent directories as needed.
pub fn save_schematic(
    data: &core::project::SchematicData,
    path: impl AsRef<Path>,
) -> Result<(), ParseError> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(path, write_schematic(data)?)?;
    Ok(())
}

/// Write a root schematic and every child sheet file relative to `path`.
pub fn save_schematic_hierarchy(
    data: &core::project::SchematicData,
    path: impl AsRef<Path>,
) -> Result<(), ParseError> {
    let path = path.as_ref();
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    save_schematic(&sheet_document(data, None), path)?;
    let mut groups: Vec<(String, Vec<&Sheet>)> = Vec::new();
    for sheet in data.sheets.iter().filter(|sheet| sheet.parent.is_some()) {
        if sheet.file_name.is_empty() {
            continue;
        }
        match groups.iter_mut().find(|(file_name, _)| *file_name == sheet.file_name) {
            Some((_, sheets)) => sheets.push(sheet),
            None => groups.push((sheet.file_name.clone(), vec![sheet])),
        }
    }
    for (file_name, instances) in groups {
        let child_path = base.join(&file_name);
        let mut document = sheet_document(data, Some(instances[0].id));
        document.sheets[0].parent = None;
        merge_shared_instance_tables(data, &mut document, &instances);
        save_schematic(&document, &child_path)?;
    }
    Ok(())
}

/// Merge per-instance reference and page tables from every sheet using one file.
///
/// `document` is the file-local document built from `instances[0]`. The shared
/// child file is written once, so every instance contributes its path record.
pub(crate) fn merge_shared_instance_tables(
    data: &core::project::SchematicData,
    document: &mut core::project::SchematicData,
    instances: &[&Sheet],
) {
    if instances.is_empty() {
        return;
    }
    let orders: Vec<Vec<&Component>> = instances
        .iter()
        .map(|sheet| {
            data.components
                .iter()
                .filter(|component| sheet.components.contains(&component.id))
                .collect()
        })
        .collect();
    let paths: Vec<Option<String>> =
        instances.iter().map(|sheet| data.sheet_instance_path(sheet.id)).collect();
    for (index, component) in document.components.iter_mut().enumerate() {
        let Some(first) = orders[0].get(index) else {
            continue;
        };
        if first.id != component.id {
            continue;
        }
        let mut table = component.instance_references.clone();
        for (slot, components) in orders.iter().enumerate() {
            let Some(source) = components.get(index) else {
                continue;
            };
            let Some(path) = paths[slot].as_ref() else {
                continue;
            };
            if slot > 0
                && (source.library_id != first.library_id
                    || source.placement.position != first.placement.position)
            {
                continue;
            }
            let reference = source.reference_designator.clone();
            if let Some(entry) = table.iter_mut().find(|entry| entry.path == *path) {
                entry.reference = reference;
            } else {
                let project = table.first().map(|entry| entry.project.clone()).unwrap_or_default();
                table.push(SymbolInstanceReference {
                    project,
                    path: path.clone(),
                    reference,
                    unit: Some(source.placement.unit.max(1)),
                    preserved: Vec::new(),
                });
            }
        }
        component.instance_references = table;
    }

    // Direct child sheet symbols in the shared file keep one page record per
    // parent instance path.
    if document.sheets.len() <= 1 {
        return;
    }
    let first_parent_path = paths[0].clone();
    for (child_index, child) in document.sheets.iter_mut().enumerate().skip(1) {
        if child.instance_pages.is_empty()
            && let (Some(page), Some(path)) = (child.page_number, first_parent_path.as_ref())
        {
            child.instance_pages.push(SheetInstancePage {
                project: String::new(),
                path: path.clone(),
                page,
                preserved: Vec::new(),
            });
        }
        for other_parent in instances.iter().skip(1) {
            let other_children: Vec<&Sheet> =
                data.sheets.iter().filter(|sheet| sheet.parent == Some(other_parent.id)).collect();
            let Some(other) = other_children.get(child_index - 1) else {
                continue;
            };
            if other.file_name != child.file_name {
                continue;
            }
            let mut entries = other.instance_pages.clone();
            if let Some(page) = other.page_number
                && let Some(path) = data.sheet_instance_path(other_parent.id)
            {
                if let Some(entry) = entries.iter_mut().find(|entry| entry.path == path) {
                    entry.page = page;
                } else if entries.is_empty() {
                    entries.push(SheetInstancePage {
                        project: String::new(),
                        path,
                        page,
                        preserved: Vec::new(),
                    });
                }
            }
            for entry in entries {
                if let Some(existing) =
                    child.instance_pages.iter_mut().find(|existing| existing.path == entry.path)
                {
                    existing.page = entry.page;
                } else {
                    child.instance_pages.push(entry);
                }
            }
        }
    }
}

/// Build the file-local data for the root or one child sheet.
pub fn sheet_document(
    data: &core::project::SchematicData,
    sheet_id: Option<Uuid>,
) -> core::project::SchematicData {
    let selected = match sheet_id {
        None => data.sheets.iter().find(|sheet| sheet.parent.is_none()).or(data.sheets.first()),
        Some(id) => data.sheets.iter().find(|sheet| sheet.id == id),
    };
    let Some(sheet) = selected else {
        return data.clone();
    };
    let mut sheets = vec![sheet.clone()];
    let direct: Vec<Sheet> = data
        .sheets
        .iter()
        .filter(|candidate| candidate.parent == Some(sheet.id))
        .cloned()
        .collect();
    let component_ids = sheet.components.clone();
    let components = data
        .components
        .iter()
        .filter(|component| {
            if sheet_id.is_none() {
                component_ids.is_empty() || component_ids.contains(&component.id)
            } else {
                component_ids.contains(&component.id)
            }
        })
        .cloned()
        .collect();
    sheets.extend(direct);
    core::project::SchematicData {
        sheets,
        symbols: data.symbols.clone(),
        nets: Vec::new(),
        components,
        source: if sheet_id.is_none() { data.source.clone() } else { sheet.source.clone() },
    }
}

/// Emit `lib_symbols`, appending any symbol definitions missing from source.
fn write_lib_symbols(
    output: &mut String,
    preserved: &[PreservedNode],
    symbols: &[Symbol],
) -> Result<(), ParseError> {
    let existing = preserved.iter().find(|node| node.head == "lib_symbols");
    let mut expression = match existing {
        Some(node) => Some(parse_document(&node.source)?),
        None => None,
    };
    let mut generated = Vec::new();
    for symbol in symbols {
        let already_present = expression.as_ref().is_some_and(|expression| {
            expression.items().is_some_and(|items| {
                items.iter().skip(1).any(|item| {
                    item.head() == Some("symbol")
                        && item.items().and_then(|values| values.get(1)).and_then(SExpr::atom)
                            == Some(symbol.name.as_str())
                })
            })
        });
        if !already_present {
            generated.push(symbol);
        }
    }
    if expression.is_none() && generated.is_empty() {
        output.push_str("  (lib_symbols)\n");
        return Ok(());
    }
    if let Some(SExpr::List(mut items)) = expression.take() {
        for symbol in generated {
            items.push(symbol_expression(symbol));
        }
        write_node(output, &SExpr::List(items).to_source(), 2);
        return Ok(());
    }
    output.push_str("  (lib_symbols\n");
    for symbol in generated {
        write_symbol_definition(output, symbol, 4);
    }
    output.push_str("  )\n");
    Ok(())
}

/// Replace or insert an embedded `lib_symbols` entry for `symbol.name`.
///
/// The typed `data.symbols` list is updated and the matching `(symbol ...)`
/// node in each preserved `lib_symbols` source is rewritten. Other embedded
/// symbols and unknown nodes stay intact. Callers use this after a library
/// update or library-link change so saving does not keep the stale definition.
pub fn set_embedded_symbol(data: &mut core::project::SchematicData, symbol: &Symbol) {
    if let Some(existing) = data.symbols.iter_mut().find(|candidate| candidate.name == symbol.name)
    {
        *existing = symbol.clone();
    } else {
        data.symbols.push(symbol.clone());
    }
    rewrite_source_lib_symbol(&mut data.source, symbol);
    for sheet in &mut data.sheets {
        rewrite_source_lib_symbol(&mut sheet.source, symbol);
    }
}

fn rewrite_source_lib_symbol(source: &mut Option<SourceDocument>, symbol: &Symbol) {
    let Some(source) = source.as_mut() else {
        return;
    };
    let Some(node) = source.preserved.iter_mut().find(|node| node.head == "lib_symbols") else {
        return;
    };
    let Ok(SExpr::List(mut items)) = parse_document(&node.source) else {
        return;
    };
    let replacement = symbol_expression(symbol);
    let position = items.iter().skip(1).position(|item| {
        item.head() == Some("symbol")
            && item.items().and_then(|values| values.get(1)).and_then(SExpr::atom)
                == Some(symbol.name.as_str())
    });
    match position {
        Some(offset) => items[offset + 1] = replacement,
        None => items.push(replacement),
    }
    node.source = SExpr::List(items).to_source();
}

pub(crate) fn symbol_expression(symbol: &Symbol) -> SExpr {
    let mut output = String::new();
    if write_symbol_definition_body(&mut output, symbol, 0).is_ok()
        && let Ok(expression) = parse_document(&output)
    {
        return expression;
    }
    SExpr::List(vec![SExpr::Atom("symbol".to_string())])
}

fn write_symbol_definition(output: &mut String, symbol: &Symbol, indent: usize) {
    let mut body = String::new();
    let _ = write_symbol_definition_body(&mut body, symbol, indent);
    for line in body.lines() {
        for _ in 0..indent {
            output.push(' ');
        }
        output.push_str(line);
        output.push('\n');
    }
}

fn write_symbol_definition_body(
    output: &mut String,
    symbol: &Symbol,
    indent: usize,
) -> Result<(), ParseError> {
    let _ = writeln!(output, "(symbol {}", quote(&symbol.name));
    if symbol.power {
        if symbol.power_global {
            output.push_str("  (power global)\n");
        } else {
            output.push_str("  (power)\n");
        }
    }
    if !symbol.pin_numbers_visible {
        output.push_str("  (pin_numbers hide)\n");
    }
    if !symbol.pin_names_visible || symbol.pin_name_offset != core::symbol::DEFAULT_PIN_NAME_OFFSET
    {
        output.push_str("  (pin_names");
        if !symbol.pin_names_visible {
            output.push_str(" hide");
        }
        if symbol.pin_name_offset != core::symbol::DEFAULT_PIN_NAME_OFFSET {
            let _ = write!(output, " (offset {})", number(symbol.pin_name_offset));
        }
        output.push_str(")\n");
    }
    for property in &symbol.properties {
        let _ = writeln!(
            output,
            "  (property {} {} (at 0 0 0) (effects (font (size 1.27 1.27))))",
            quote(&property.name),
            quote(&property.value)
        );
    }
    if !symbol.embedded_files.is_empty() {
        output.push_str("  (embedded_files\n");
        for file in &symbol.embedded_files {
            let _ = writeln!(output, "    (file {}", quote(&file.name));
            let _ = writeln!(output, "      (type {})", quote(&file.file_type));
            let _ = writeln!(output, "      (data {})", quote(&file.data));
            output.push_str("    )\n");
        }
        output.push_str("  )\n");
    }
    let mut groups = BTreeMap::<(u32, u32), Vec<&core::symbol::SymbolGraphic>>::new();
    for graphic in &symbol.graphics {
        let style = graphic.style();
        groups.entry((style.unit, style.body_style)).or_default().push(graphic);
    }
    let mut pin_groups = BTreeMap::<(u32, u32), Vec<&core::Pin>>::new();
    for pin in &symbol.pins {
        pin_groups.entry((pin.unit, pin.body_style)).or_default().push(pin);
    }
    let mut keys: BTreeSet<(u32, u32)> = groups.keys().copied().collect();
    keys.extend(pin_groups.keys().copied());
    for (unit, body_style) in keys {
        let base = symbol.name.rsplit(':').next().unwrap_or(&symbol.name);
        let _ = writeln!(output, "  (symbol \"{base}_{unit}_{body_style}\"");
        for graphic in groups.get(&(unit, body_style)).into_iter().flatten() {
            write_symbol_graphic(output, graphic, indent + 2);
        }
        for pin in pin_groups.get(&(unit, body_style)).into_iter().flatten() {
            write_symbol_pin(output, pin);
        }
        output.push_str("  )\n");
    }
    output.push_str(")\n");
    Ok(())
}

fn write_symbol_graphic(output: &mut String, graphic: &core::symbol::SymbolGraphic, indent: usize) {
    let pad = " ".repeat(indent + 2);
    let stroke_fill = |style: &core::symbol::SymbolGraphicStyle| {
        let fill = match style.fill {
            core::symbol::SymbolFill::None => "none",
            core::symbol::SymbolFill::Outline => "outline",
            core::symbol::SymbolFill::Background => "background",
        };
        format!(
            "(stroke (width {}) (type default)) (fill (type {fill}))",
            number(style.stroke_width)
        )
    };
    match graphic {
        core::symbol::SymbolGraphic::Rectangle { start, end, style } => {
            let _ = writeln!(output, "{pad}(rectangle");
            let _ = writeln!(output, "{pad}  (start {} {})", number(start.x), number(start.y));
            let _ = writeln!(output, "{pad}  (end {} {})", number(end.x), number(end.y));
            let _ = writeln!(output, "{pad}  {}", stroke_fill(style));
            let _ = writeln!(output, "{pad})");
        }
        core::symbol::SymbolGraphic::Polyline { points, style } => {
            let _ = writeln!(output, "{pad}(polyline");
            output.push_str(&format!("{pad}  (pts"));
            for point in points {
                let _ = write!(output, " (xy {} {})", number(point.x), number(point.y));
            }
            output.push_str(")\n");
            let _ = writeln!(output, "{pad}  {}", stroke_fill(style));
            let _ = writeln!(output, "{pad})");
        }
        core::symbol::SymbolGraphic::Circle { center, radius, style } => {
            let _ = writeln!(output, "{pad}(circle");
            let _ = writeln!(output, "{pad}  (center {} {})", number(center.x), number(center.y));
            let _ = writeln!(output, "{pad}  (radius {})", number(*radius));
            let _ = writeln!(output, "{pad}  {}", stroke_fill(style));
            let _ = writeln!(output, "{pad})");
        }
        core::symbol::SymbolGraphic::Arc { start, mid, end, style } => {
            let _ = writeln!(output, "{pad}(arc");
            let _ = writeln!(output, "{pad}  (start {} {})", number(start.x), number(start.y));
            let _ = writeln!(output, "{pad}  (mid {} {})", number(mid.x), number(mid.y));
            let _ = writeln!(output, "{pad}  (end {} {})", number(end.x), number(end.y));
            let _ = writeln!(output, "{pad}  {}", stroke_fill(style));
            let _ = writeln!(output, "{pad})");
        }
        core::symbol::SymbolGraphic::Text {
            text, position, rotation, font_size, hidden, ..
        } => {
            let size = number(*font_size);
            let hide = if *hidden { " hide" } else { "" };
            let _ = writeln!(
                output,
                "{pad}(text {} (at {} {} {}) (effects (font (size {size} {size})){hide}))",
                quote(text),
                number(position.x),
                number(position.y),
                number(rotation * 10.0),
            );
        }
    }
}

fn write_symbol_pin(output: &mut String, pin: &core::Pin) {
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
    let graphic = match &pin.graphic {
        core::symbol::PinGraphic::Line => "line",
        core::symbol::PinGraphic::Inverted => "inverted",
        core::symbol::PinGraphic::Clock => "clock",
        core::symbol::PinGraphic::InvertedClock => "inverted_clock",
        core::symbol::PinGraphic::InputLow => "input_low",
        core::symbol::PinGraphic::ClockLow => "clock_low",
        core::symbol::PinGraphic::OutputLow => "output_low",
        core::symbol::PinGraphic::EdgeClockHigh => "edge_clock_high",
        core::symbol::PinGraphic::NonLogic => "non_logic",
        core::symbol::PinGraphic::Unsupported(_) => "line",
    };
    let mut alternates = String::new();
    for alternate in &pin.alternates {
        let name = alternate.name.trim();
        if name.is_empty() {
            continue;
        }
        let _ = write!(
            alternates,
            " (alternate {} {} {})",
            quote(name),
            pin_type_keyword(alternate.electrical_type),
            graphic
        );
    }
    let _ = writeln!(
        output,
        "    (pin {electrical} {graphic} (at {} {} {}) (length {}){} (name {}) (number {}){})",
        number(pin.position.x),
        number(pin.position.y),
        number(pin.position.angle),
        number(pin.length),
        if pin.visible { "" } else { " hide" },
        quote(&pin.name),
        quote(&pin.number),
        alternates
    );
}

/// Match a KiCad net-name pattern with `*` and `?` wildcards.
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let pattern = pattern.as_bytes();
    let text = text.as_bytes();
    let (mut p, mut t) = (0usize, 0usize);
    let mut star = None;
    let mut retry = 0usize;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == b'?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == b'*' {
            star = Some(p);
            retry = t;
            p += 1;
        } else if let Some(star) = star {
            p = star + 1;
            retry += 1;
            t = retry;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == b'*' {
        p += 1;
    }
    p == pattern.len()
}

/// One project pattern-based net class assignment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetClassPattern {
    /// Net name pattern; `*` matches any run of characters and `?` one.
    pub pattern: String,
    /// Net class assigned to matching nets.
    pub net_class: String,
}

/// A `.kicad_pro` project file retained as JSON.
///
/// KiCad's project file is JSON with many editor settings KaiCad does not
/// model. Keeping the parsed value lets the CLI read a project and write it
/// back without silently discarding those settings.
#[derive(Debug, Clone)]
pub struct ProjectFile {
    /// Project file content.
    pub value: serde_json::Value,
    /// Path recorded by the caller, when loaded from disk.
    pub path: Option<String>,
}

impl ProjectFile {
    /// Parse project JSON, rejecting non-object documents.
    pub fn parse(input: &str) -> Result<Self, ParseError> {
        let value: serde_json::Value = serde_json::from_str(input)
            .map_err(|error| ParseError::Syntax(format!("invalid .kicad_pro JSON: {error}")))?;
        if !value.is_object() {
            return Err(ParseError::Unsupported(
                ".kicad_pro root must be a JSON object".to_string(),
            ));
        }
        Ok(Self { value, path: None })
    }

    /// Load a `.kicad_pro` file.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, ParseError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path)?;
        let mut project = Self::parse(&text)?;
        project.path = Some(path.display().to_string());
        Ok(project)
    }

    /// Write the project as pretty JSON with one trailing newline.
    pub fn to_json(&self) -> Result<String, ParseError> {
        let mut json = serde_json::to_string_pretty(&self.value)
            .map_err(|error| ParseError::Syntax(format!("cannot serialize .kicad_pro: {error}")))?;
        json.push('\n');
        Ok(json)
    }

    /// Map KiCad's project-level board rules onto [`pcb::DrcRules`].
    ///
    /// KiCad uses `0.0` for an unconstrained rule; non-positive values keep
    /// KaiCad's default instead of becoming an invalid DRC limit. Unknown
    /// project settings remain untouched in [`ProjectFile::value`].
    pub fn drc_rules(&self) -> pcb::DrcRules {
        let mut rules = pcb::DrcRules::default();
        // KiCad DRC takes the default netclass clearance as the base copper
        // gap. The board min_clearance value is a separate lower bound and is
        // commonly zero, meaning unset.
        if let Some(clearance) = self.default_netclass_clearance() {
            rules.clearance = clearance;
        }
        let Some(value) = self.value.pointer("/board/design_settings/rules") else {
            return rules;
        };
        let number = |key: &str| {
            value
                .get(key)
                .and_then(serde_json::Value::as_f64)
                .filter(|value| value.is_finite() && *value > 0.0)
        };
        if let Some(value) = number("min_clearance") {
            rules.clearance = rules.clearance.max(value);
        }
        if let Some(value) = number("min_track_width") {
            rules.min_track_width = value;
        }
        if let Some(value) = number("min_via_annular_width") {
            rules.min_annular_ring = value;
        }
        rules.min_copper_edge_clearance = number("min_copper_edge_clearance");
        rules
    }

    fn default_netclass_clearance(&self) -> Option<f64> {
        self.value
            .pointer("/net_settings/classes")
            .and_then(serde_json::Value::as_array)?
            .iter()
            .find(|entry| {
                entry
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|name| name.trim().eq_ignore_ascii_case("Default"))
            })
            .and_then(|entry| entry.get("clearance"))
            .and_then(serde_json::Value::as_f64)
            .filter(|value| value.is_finite() && *value > 0.0)
    }

    /// Named `net_settings.classes` entries with their positive limits.
    ///
    /// Classes without a limit are skipped and the `Default` class is left to
    /// board-wide rules, as in [`Self::net_classes_for`]. Members are empty;
    /// use this to copy project rule limits to board net classes that the
    /// schematic created without limits.
    pub fn net_class_limits(&self) -> Vec<pcb::constraints::NetClass> {
        let Some(classes) =
            self.value.pointer("/net_settings/classes").and_then(serde_json::Value::as_array)
        else {
            return Vec::new();
        };
        let positive = |entry: &serde_json::Value, key: &str| {
            entry
                .get(key)
                .and_then(serde_json::Value::as_f64)
                .filter(|value| value.is_finite() && *value > 0.0)
        };
        let mut result = Vec::new();
        for entry in classes {
            let Some(name) = entry.get("name").and_then(serde_json::Value::as_str).map(str::trim)
            else {
                continue;
            };
            if name.is_empty() || name.eq_ignore_ascii_case("Default") {
                continue;
            }
            let class = pcb::constraints::NetClass {
                name: name.to_string(),
                members: Vec::new(),
                clearance: positive(entry, "clearance"),
                track_width: positive(entry, "track_width"),
                via_diameter: positive(entry, "via_diameter"),
                via_drill: positive(entry, "via_drill"),
                diff_pair_width: positive(entry, "diff_pair_width"),
                diff_pair_gap: positive(entry, "diff_pair_gap"),
            };
            let has_limits = class.clearance.is_some()
                || class.track_width.is_some()
                || class.via_diameter.is_some()
                || class.via_drill.is_some()
                || class.diff_pair_width.is_some()
                || class.diff_pair_gap.is_some();
            if has_limits {
                result.push(class);
            }
        }
        result
    }

    /// Pattern-based net class assignments from `net_settings.netclass_patterns`.
    ///
    /// Empty patterns or class names are skipped. Order follows the project
    /// file and exact duplicates are removed.
    pub fn netclass_patterns(&self) -> Vec<NetClassPattern> {
        let mut patterns = Vec::new();
        for entry in self
            .value
            .pointer("/net_settings/netclass_patterns")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(pattern) =
                entry.get("pattern").and_then(serde_json::Value::as_str).map(str::trim)
            else {
                continue;
            };
            let Some(net_class) =
                entry.get("netclass").and_then(serde_json::Value::as_str).map(str::trim)
            else {
                continue;
            };
            if pattern.is_empty() || net_class.is_empty() {
                continue;
            }
            let assignment =
                NetClassPattern { pattern: pattern.to_string(), net_class: net_class.to_string() };
            if !patterns.contains(&assignment) {
                patterns.push(assignment);
            }
        }
        patterns
    }

    /// Explicit net to net-class assignments from `net_settings`.
    ///
    /// KiCad 10 writes a list of class names per net; older files use one
    /// string. Names are trimmed and sorted without duplicates.
    pub fn netclass_assignments(&self) -> BTreeMap<String, Vec<String>> {
        let mut assignments: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let Some(entries) = self
            .value
            .pointer("/net_settings/netclass_assignments")
            .and_then(serde_json::Value::as_object)
        else {
            return assignments;
        };
        for (net, value) in entries {
            let net = net.trim();
            if net.is_empty() {
                continue;
            }
            let mut classes: Vec<String> = match value {
                serde_json::Value::String(class) => vec![class.clone()],
                serde_json::Value::Array(classes) => classes
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_string)
                    .collect(),
                _ => continue,
            };
            classes = classes
                .into_iter()
                .map(|class| class.trim().to_string())
                .filter(|class| !class.is_empty())
                .collect();
            classes.sort();
            classes.dedup();
            if !classes.is_empty() {
                assignments.insert(net.to_string(), classes);
            }
        }
        assignments
    }

    /// Replace `net_settings.netclass_patterns`, keeping other settings.
    pub fn set_netclass_patterns(&mut self, patterns: &[NetClassPattern]) {
        let Some(root) = self.value.as_object_mut() else { return };
        let net_settings = root
            .entry("net_settings".to_string())
            .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
        let Some(net_settings) = net_settings.as_object_mut() else { return };
        let entries: Vec<serde_json::Value> = patterns
            .iter()
            .filter(|pattern| {
                !pattern.pattern.trim().is_empty() && !pattern.net_class.trim().is_empty()
            })
            .map(|pattern| {
                serde_json::json!({
                    "pattern": pattern.pattern.trim(),
                    "netclass": pattern.net_class.trim(),
                })
            })
            .collect();
        net_settings.insert("netclass_patterns".to_string(), serde_json::Value::Array(entries));
    }

    /// Replace `net_settings.netclass_assignments`, keeping other settings.
    ///
    /// Values are written in KiCad 10's list form.
    pub fn set_netclass_assignments(&mut self, assignments: &BTreeMap<String, Vec<String>>) {
        let Some(root) = self.value.as_object_mut() else { return };
        let net_settings = root
            .entry("net_settings".to_string())
            .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
        let Some(net_settings) = net_settings.as_object_mut() else { return };
        let mut object = serde_json::Map::new();
        for (net, classes) in assignments {
            let net = net.trim();
            if net.is_empty() {
                continue;
            }
            let mut classes: Vec<String> = classes
                .iter()
                .map(|class| class.trim().to_string())
                .filter(|class| !class.is_empty())
                .collect();
            classes.sort();
            classes.dedup();
            if !classes.is_empty() {
                object.insert(net.to_string(), serde_json::json!(classes));
            }
        }
        net_settings.insert("netclass_assignments".to_string(), serde_json::Value::Object(object));
    }

    /// Build board net classes from the project net settings.
    ///
    /// Explicit assignments and project patterns are resolved against the
    /// board's net names. The Default class becomes the board-wide clearance
    /// in [`ProjectFile::drc_rules`] and is not duplicated here.
    pub fn net_classes_for(&self, board: &pcb::PcbDesign) -> Vec<pcb::NetClass> {
        let Some(classes) =
            self.value.pointer("/net_settings/classes").and_then(serde_json::Value::as_array)
        else {
            return Vec::new();
        };
        let assignments = self.netclass_assignments();
        let patterns = self.netclass_patterns();
        let positive = |entry: &serde_json::Value, key: &str| {
            entry
                .get(key)
                .and_then(serde_json::Value::as_f64)
                .filter(|value| value.is_finite() && *value > 0.0)
        };
        let mut result = Vec::new();
        for entry in classes {
            let Some(name) = entry.get("name").and_then(serde_json::Value::as_str).map(str::trim)
            else {
                continue;
            };
            if name.is_empty() || name.eq_ignore_ascii_case("Default") {
                continue;
            }
            let mut members = Vec::new();
            for (net, classes) in &assignments {
                if classes.iter().any(|class| class == name) && !members.contains(net) {
                    members.push(net.clone());
                }
            }
            for pattern in &patterns {
                if pattern.net_class != name {
                    continue;
                }
                for net in &board.nets {
                    if wildcard_match(&pattern.pattern, &net.name) && !members.contains(&net.name) {
                        members.push(net.name.clone());
                    }
                }
            }
            members.sort();
            members.dedup();
            result.push(pcb::constraints::NetClass {
                name: name.to_string(),
                members,
                clearance: positive(entry, "clearance"),
                track_width: positive(entry, "track_width"),
                via_diameter: positive(entry, "via_diameter"),
                via_drill: positive(entry, "via_drill"),
                diff_pair_width: positive(entry, "diff_pair_width"),
                diff_pair_gap: positive(entry, "diff_pair_gap"),
            });
        }
        result
    }

    /// Apply project DRC limits and net classes to a loaded board.
    pub fn apply_to_board(&self, board: &mut pcb::PcbDesign) {
        board.rules = self.drc_rules();
        board.net_classes = self.net_classes_for(board);
    }

    /// Net-class names declared in the project's `net_settings.classes` list.
    ///
    /// Names are trimmed and sorted without duplicates. Missing or malformed
    /// entries are ignored so ERC can still run on incomplete project files.
    pub fn netclass_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .value
            .pointer("/net_settings/classes")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.get("name").and_then(serde_json::Value::as_str))
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// Save the project, creating parent directories as needed.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), ParseError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        std::fs::write(path, self.to_json()?)?;
        Ok(())
    }
}

fn parse_lib_symbols(node: &SExpr, symbols: &mut Vec<Symbol>, warnings: &mut Warnings) {
    for item in node.items().unwrap_or_default().iter().skip(1) {
        if item.head() != Some("symbol") {
            continue;
        }
        match super::parse_symbol(item, "") {
            Ok(mut symbol) => {
                // Embedded schematic lib_symbols are keyed by lib_id string; keep name as-is.
                if symbol.name.is_empty() {
                    warnings.note("embedded lib_symbol missing name".to_string());
                }
                // Library field is not meaningful for embedded cache.
                symbol.library.clear();
                symbols.push(symbol);
            }
            Err(error) => {
                warnings.note(format!("could not parse embedded lib_symbol: {error}"));
            }
        }
    }
}

fn parse_component(
    node: &SExpr,
    index: usize,
    warnings: &mut Warnings,
) -> Result<Component, ParseError> {
    let items = node.items().unwrap_or_default();
    let lib_id = child_atom(node, "lib_id").unwrap_or_default();
    let (position, rotation) = parse_at(node)?;
    let property_placements = parse_property_placements(node);
    let unit = node
        .child("unit")
        .and_then(|unit| unit.get(1))
        .and_then(SExpr::atom)
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(1);
    let body_style = node
        .child("convert")
        .and_then(|value| value.get(1))
        .and_then(SExpr::atom)
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(1);
    let mirror =
        node.child("mirror").and_then(|mirror| match mirror.get(1).and_then(SExpr::atom) {
            Some("x") => Some(ComponentMirror::X),
            Some("y") => Some(ComponentMirror::Y),
            _ => None,
        });
    let uuid = parse_uuid(node);
    let properties = parse_properties(node);
    let reference = properties
        .iter()
        .find(|property| property.name == "Reference")
        .map(|property| property.value.clone())
        .unwrap_or_else(|| format!("U{index}"));
    let footprint = properties
        .iter()
        .find(|property| property.name == "Footprint")
        .map(|property| property.value.clone())
        .unwrap_or_default();
    let lib_name = child_atom(node, "lib_name").unwrap_or_default();
    let mut pins = Vec::new();
    for child in items.iter().skip(1) {
        if child.head() == Some("pin") {
            let number = child
                .items()
                .and_then(|items| items.get(1))
                .and_then(SExpr::atom)
                .unwrap_or_default()
                .to_string();
            let pin_uuid = child
                .child("uuid")
                .and_then(|uuid| uuid.get(1))
                .and_then(SExpr::atom)
                .and_then(|value| Uuid::parse_str(value).ok());
            let alternate = child
                .child("alternate")
                .and_then(|alternate| alternate.get(1))
                .and_then(SExpr::atom)
                .unwrap_or_default()
                .to_string();
            pins.push(ComponentPin { number, uuid: pin_uuid, alternate });
        }
    }
    if lib_id.is_empty() {
        warnings.note(format!("component '{reference}' has no lib_id"));
    }
    let symbol_id =
        Uuid::new_v5(&Uuid::NAMESPACE_OID, format!("kicad-schematic-symbol|{lib_id}").as_bytes());
    let footprint_id = if footprint.is_empty() {
        Uuid::nil()
    } else {
        Uuid::new_v5(&Uuid::NAMESPACE_OID, format!("kicad-footprint|{footprint}").as_bytes())
    };
    let id = uuid.unwrap_or_else(|| {
        Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("kicad-schematic-component|{index}|{lib_id}|{reference}").as_bytes(),
        )
    });
    let instance_references = parse_component_instance_references(node);

    let mut preserved = Vec::new();
    for child in items.iter().skip(1) {
        if matches!(child.head(), Some("lib_id" | "at" | "unit" | "uuid")) {
            continue;
        }
        if let Some(node) = preserved_node(child) {
            preserved.push(node);
        }
    }

    Ok(Component {
        id,
        reference_designator: reference,
        symbol_id,
        footprint_id,
        properties,
        placement: ComponentPlacement { position, rotation, unit, body_style, mirror },
        library_id: lib_id,
        lib_name,
        pins,
        property_placements,
        preserved,
        instance_references,
    })
}

fn find_child_list<'a>(items: &'a [SExpr], name: &str) -> Option<&'a [SExpr]> {
    items.iter().find_map(|item| {
        let child = item.items()?;
        (child.first()?.atom()? == name).then_some(child)
    })
}

fn parse_text_effects(effects: &[SExpr]) -> (f64, [bool; 4]) {
    let font_size = find_child_list(effects, "font")
        .and_then(|font| find_child_list(font, "size"))
        .and_then(|size| size.get(1)?.atom()?.parse::<f64>().ok())
        .filter(|size| size.is_finite() && *size > 0.0)
        .unwrap_or(DEFAULT_PROPERTY_FONT_SIZE);
    let mut justify = [false; 4];
    if let Some(node) = find_child_list(effects, "justify") {
        for token in node.iter().skip(1).filter_map(SExpr::atom) {
            match token {
                "left" => justify[0] = true,
                "right" => justify[1] = true,
                "top" => justify[2] = true,
                "bottom" => justify[3] = true,
                _ => {}
            }
        }
    }
    (font_size, justify)
}

fn parse_text_font_flag(effects: &[SExpr], flag: &str) -> bool {
    find_child_list(effects, "font").is_some_and(|font| {
        font.iter().skip(1).any(|item| {
            item.atom() == Some(flag)
                || (item.head() == Some(flag)
                    && item.items().is_some_and(|items| {
                        items.get(1).and_then(SExpr::atom).is_none_or(|value| value != "no")
                    }))
        })
    })
}

fn parse_property_show_name(item: &SExpr) -> bool {
    item.child("show_name").is_some_and(|show| {
        show.get(1).and_then(SExpr::atom).is_none_or(|value| value == "yes" || value == "true")
    })
}

fn parse_property_placements(node: &SExpr) -> Vec<ComponentPropertyPlacement> {
    node.items()
        .unwrap_or_default()
        .iter()
        .filter(|item| item.head() == Some("property"))
        .filter_map(|item| {
            let name = item.items()?.get(1)?.atom()?.to_string();
            let (position, rotation) = parse_at(item).ok()?;
            let effects = item.child("effects").unwrap_or_default();
            let (font_size, justify) = parse_text_effects(effects);
            Some(ComponentPropertyPlacement {
                name,
                position,
                rotation,
                font_size,
                justify_left: justify[0],
                justify_right: justify[1],
                justify_top: justify[2],
                justify_bottom: justify[3],
                visible: !property_hidden(item, effects),
                show_name: parse_property_show_name(item),
                italic: parse_text_font_flag(effects, "italic"),
                bold: parse_text_font_flag(effects, "bold"),
            })
        })
        .collect()
}

/// Whether a property's effects carry KiCad's hide flag.
fn property_hidden(item: &SExpr, effects: &[SExpr]) -> bool {
    effects.iter().any(|effect| {
        effect.atom() == Some("hide")
            || (effect.head() == Some("hide")
                && effect.items().is_some_and(|items| {
                    items.get(1).and_then(SExpr::atom).is_none_or(|value| value != "no")
                }))
    }) || item
        .child("hide")
        .is_some_and(|hide| hide.get(1).and_then(SExpr::atom).is_none_or(|value| value != "no"))
}

fn parse_properties(node: &SExpr) -> Vec<ComponentProperty> {
    node.items()
        .unwrap_or_default()
        .iter()
        .filter(|item| item.head() == Some("property"))
        .filter_map(|item| {
            let items = item.items()?;
            Some(ComponentProperty {
                name: items.get(1)?.atom()?.to_string(),
                value: items.get(2)?.atom()?.to_string(),
            })
        })
        .collect()
}

fn parse_wire(node: &SExpr, warnings: &mut Warnings) -> Result<Wire, ParseError> {
    let points = node
        .child("pts")
        .ok_or_else(|| ParseError::Syntax("wire is missing its points".to_string()))?;
    let mut wire_points = Vec::new();
    for point in points.iter().skip(1) {
        if point.head() != Some("xy") {
            continue;
        }
        let values = point.items().unwrap_or_default();
        wire_points.push(WirePoint {
            x: number_at(values, 1, "wire x")?,
            y: number_at(values, 2, "wire y")?,
        });
    }
    if wire_points.len() < 2 {
        return Err(ParseError::Unsupported("wire has fewer than two points".to_string()));
    }
    let id = parse_uuid(node).unwrap_or_else(|| {
        let mut seed = String::from("kicad-schematic-wire");
        for point in &wire_points {
            let _ = write!(seed, "|{}|{}", point.x, point.y);
        }
        Uuid::new_v5(&Uuid::NAMESPACE_OID, seed.as_bytes())
    });
    if node.child("stroke").is_none() {
        warnings.note("wire has no stroke; export will use KiCad's default");
    }
    Ok(Wire { id, points: wire_points, preserved: preserved_children(node, &["pts", "uuid"]) })
}

fn parse_bus(node: &SExpr, warnings: &mut Warnings) -> Result<Bus, ParseError> {
    let points = node
        .child("pts")
        .ok_or_else(|| ParseError::Syntax("bus is missing its points".to_string()))?;
    let mut bus_points = Vec::new();
    for point in points.iter().skip(1) {
        if point.head() != Some("xy") {
            continue;
        }
        let values = point.items().unwrap_or_default();
        bus_points.push(BusPoint {
            x: number_at(values, 1, "bus x")?,
            y: number_at(values, 2, "bus y")?,
        });
    }
    if bus_points.len() < 2 {
        return Err(ParseError::Unsupported("bus has fewer than two points".to_string()));
    }
    let id = parse_uuid(node).unwrap_or_else(|| {
        let mut seed = String::from("kicad-schematic-bus");
        for point in &bus_points {
            let _ = write!(seed, "|{}|{}", point.x, point.y);
        }
        Uuid::new_v5(&Uuid::NAMESPACE_OID, seed.as_bytes())
    });
    if node.child("stroke").is_none() {
        warnings.note("bus has no stroke; export will use KiCad's default");
    }
    Ok(Bus { id, points: bus_points, preserved: preserved_children(node, &["pts", "uuid"]) })
}

fn parse_bus_alias(node: &SExpr) -> Result<BusAlias, ParseError> {
    let items = node
        .items()
        .ok_or_else(|| ParseError::Syntax("bus alias is missing its name".to_string()))?;
    let name = items
        .get(1)
        .and_then(SExpr::atom)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| ParseError::Syntax("bus alias is missing its name".to_string()))?;
    let members_node = node
        .child("members")
        .ok_or_else(|| ParseError::Syntax("bus alias is missing its members".to_string()))?;
    let mut members = Vec::new();
    for item in members_node.iter().skip(1) {
        let member =
            item.atom().map(str::trim).filter(|member| !member.is_empty()).ok_or_else(|| {
                ParseError::Syntax("bus alias member must be a nonempty string".to_string())
            })?;
        members.push(member.to_string());
    }
    Ok(BusAlias {
        name: name.to_string(),
        members,
        preserved: preserved_children(node, &["members"]),
    })
}

fn parse_bus_entry(node: &SExpr) -> Result<BusEntry, ParseError> {
    let (position, _) = parse_at(node)?;
    let size_items = node
        .child("size")
        .ok_or_else(|| ParseError::Syntax("bus entry is missing its size".to_string()))?;
    let size = Point::new(
        number_at(size_items, 1, "bus entry width")?,
        number_at(size_items, 2, "bus entry height")?,
    );
    let id = parse_uuid(node).unwrap_or_else(|| {
        Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!(
                "kicad-schematic-bus-entry|{}|{}|{}|{}",
                position.x, position.y, size.x, size.y
            )
            .as_bytes(),
        )
    });
    Ok(BusEntry {
        id,
        position,
        size,
        preserved: preserved_children(node, &["at", "size", "uuid"]),
    })
}

fn parse_directive_label(node: &SExpr) -> Result<DirectiveLabel, ParseError> {
    let items = node.items().unwrap_or_default();
    let text = items.get(1).and_then(SExpr::atom).unwrap_or_default().to_string();
    let (position, rotation) = parse_at(node)?;
    let length = child_atom(node, "length")
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
        .unwrap_or(2.54);
    let shape = child_atom(node, "shape").unwrap_or_else(|| "round".to_string());
    let font_size =
        node.child("effects").map(parse_text_effects).map(|(size, _)| size).unwrap_or(1.27);
    let id = parse_uuid(node).unwrap_or_else(|| {
        let seed = format!(
            "kicad-schematic-directive-label|{text}|{}|{}|{rotation}",
            position.x, position.y
        );
        Uuid::new_v5(&Uuid::NAMESPACE_OID, seed.as_bytes())
    });
    let mut fields = Vec::new();
    for property in items.iter().filter(|item| item.head() == Some("property")) {
        let values = property.items().unwrap_or_default();
        let Some(name) = values.get(1).and_then(SExpr::atom) else {
            continue;
        };
        let value = values.get(2).and_then(SExpr::atom).unwrap_or_default();
        fields.push(DirectiveField {
            name: name.to_string(),
            value: value.to_string(),
            preserved: preserved_children(property, &[]),
        });
    }
    Ok(DirectiveLabel {
        id,
        text,
        position,
        rotation,
        length,
        shape,
        font_size,
        fields,
        preserved: preserved_children(node, &["length", "shape", "at", "uuid", "property"]),
    })
}

fn parse_rule_bool(node: &SExpr, name: &str, default: bool) -> bool {
    node.child(name)
        .and_then(|child| child.get(1))
        .and_then(SExpr::atom)
        .map(|value| matches!(value, "yes" | "true" | "1"))
        .unwrap_or(default)
}

fn parse_rule_area(node: &SExpr) -> Result<RuleArea, ParseError> {
    let shape = node
        .items()
        .unwrap_or_default()
        .iter()
        .find(|item| matches!(item.head(), Some("polyline" | "rectangle")))
        .ok_or_else(|| ParseError::Syntax("rule_area is missing its shape".to_string()))?;
    let (width, fill) = parse_graphic_style(shape);
    let stroke_type = shape
        .child("stroke")
        .and_then(|stroke| stroke.iter().skip(1).find(|item| item.head() == Some("type")))
        .and_then(SExpr::items)
        .and_then(|items| items.get(1))
        .and_then(SExpr::atom)
        .unwrap_or("dash")
        .to_string();
    let points = if shape.head() == Some("rectangle") {
        let start = parse_graphic_point(shape, "start")?;
        let end = parse_graphic_point(shape, "end")?;
        vec![start, Point::new(end.x, start.y), end, Point::new(start.x, end.y)]
    } else {
        parse_graphic_points(shape, "pts")?
    };
    if points.len() < 3 {
        return Err(ParseError::Unsupported("rule_area has fewer than three points".to_string()));
    }
    let id = parse_uuid(shape).or_else(|| parse_uuid(node)).unwrap_or_else(|| {
        let seed = format!("kicad-schematic-rule-area|{}", node.to_source());
        Uuid::new_v5(&Uuid::NAMESPACE_OID, seed.as_bytes())
    });
    Ok(RuleArea {
        id,
        points,
        width,
        stroke_type,
        fill,
        exclude_from_sim: parse_rule_bool(node, "exclude_from_sim", false),
        in_bom: parse_rule_bool(node, "in_bom", true),
        on_board: parse_rule_bool(node, "on_board", true),
        dnp: parse_rule_bool(node, "dnp", false),
        preserved: preserved_children(
            node,
            &["exclude_from_sim", "in_bom", "on_board", "dnp", "polyline", "rectangle"],
        ),
    })
}

fn parse_graphic_style(node: &SExpr) -> (f64, bool) {
    let width = node
        .child("stroke")
        .and_then(|stroke| stroke.iter().skip(1).find(|item| item.head() == Some("width")))
        .and_then(SExpr::items)
        .and_then(|items| items.get(1))
        .and_then(SExpr::atom)
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value >= 0.0)
        .unwrap_or(0.0);
    let fill = node
        .child("fill")
        .and_then(|fill| fill.iter().skip(1).find(|item| item.head() == Some("type")))
        .and_then(SExpr::items)
        .and_then(|items| items.get(1))
        .and_then(SExpr::atom)
        .is_some_and(|kind| matches!(kind, "outline" | "background" | "color"));
    (width, fill)
}

fn parse_graphic_points(node: &SExpr, field: &str) -> Result<Vec<Point>, ParseError> {
    let points = node
        .child("pts")
        .ok_or_else(|| ParseError::Syntax(format!("graphic is missing '{field}'")))?;
    let mut output = Vec::new();
    for point in points.iter().skip(1) {
        if point.head() != Some("xy") {
            continue;
        }
        let values = point.items().unwrap_or_default();
        output.push(Point::new(
            number_at(values, 1, "graphic x")?,
            number_at(values, 2, "graphic y")?,
        ));
    }
    Ok(output)
}

fn parse_graphic_point(node: &SExpr, field: &str) -> Result<Point, ParseError> {
    let items = node
        .child(field)
        .ok_or_else(|| ParseError::Syntax(format!("graphic is missing its {field}")))?;
    Ok(Point::new(number_at(items, 1, "graphic x")?, number_at(items, 2, "graphic y")?))
}

fn parse_sheet_graphic(node: &SExpr, head: &str) -> Result<SheetGraphic, ParseError> {
    let (width, fill) = parse_graphic_style(node);
    let by_position = |seed: String| {
        parse_uuid(node).unwrap_or_else(|| Uuid::new_v5(&Uuid::NAMESPACE_OID, seed.as_bytes()))
    };
    match head {
        "polyline" => {
            let points = parse_graphic_points(node, "pts")?;
            if points.len() < 2 {
                return Err(ParseError::Unsupported(
                    "polyline has fewer than two points".to_string(),
                ));
            }
            let seed = format!("kicad-schematic-polyline|{}", node.to_source());
            Ok(SheetGraphic::Polyline {
                id: by_position(seed),
                points,
                width,
                fill,
                preserved: preserved_children(node, &["pts", "uuid"]),
            })
        }
        "bezier" => {
            let points = parse_graphic_points(node, "pts")?;
            if points.len() < 4 {
                return Err(ParseError::Unsupported(
                    "bezier curve has fewer than four control points".to_string(),
                ));
            }
            let seed = format!("kicad-schematic-bezier|{}", node.to_source());
            Ok(SheetGraphic::Bezier {
                id: by_position(seed),
                points,
                width,
                fill,
                preserved: preserved_children(node, &["pts", "uuid"]),
            })
        }
        "rectangle" => {
            let start = parse_graphic_point(node, "start")?;
            let end = parse_graphic_point(node, "end")?;
            let seed = format!("kicad-schematic-rectangle|{}", node.to_source());
            Ok(SheetGraphic::Rectangle {
                id: by_position(seed),
                start,
                end,
                width,
                fill,
                preserved: preserved_children(node, &["start", "end", "uuid"]),
            })
        }
        "circle" => {
            let center = parse_graphic_point(node, "center")?;
            let radius_items = node
                .child("radius")
                .ok_or_else(|| ParseError::Syntax("circle is missing its radius".to_string()))?;
            let radius = number_at(radius_items, 1, "circle radius")?;
            if radius <= 0.0 {
                return Err(ParseError::Unsupported("circle radius must be positive".to_string()));
            }
            let seed = format!("kicad-schematic-circle|{}", node.to_source());
            Ok(SheetGraphic::Circle {
                id: by_position(seed),
                center,
                radius,
                width,
                fill,
                preserved: preserved_children(node, &["center", "radius", "uuid"]),
            })
        }
        "arc" => {
            let start = parse_graphic_point(node, "start")?;
            let mid = parse_graphic_point(node, "mid")?;
            let end = parse_graphic_point(node, "end")?;
            let seed = format!("kicad-schematic-arc|{}", node.to_source());
            Ok(SheetGraphic::Arc {
                id: by_position(seed),
                start,
                mid,
                end,
                width,
                fill,
                preserved: preserved_children(node, &["start", "mid", "end", "uuid"]),
            })
        }
        "text" => {
            let items = node.items().unwrap_or_default();
            let text = items.get(1).and_then(SExpr::atom).unwrap_or_default().to_string();
            let (position, rotation) = parse_at(node)?;
            let font_size = node
                .child("effects")
                .and_then(|effects| effects.iter().find(|item| item.head() == Some("font")))
                .and_then(SExpr::items)
                .and_then(|font| font.iter().find(|item| item.head() == Some("size")))
                .and_then(SExpr::items)
                .and_then(|size| size.get(1))
                .and_then(SExpr::atom)
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|value| value.is_finite() && *value > 0.0)
                .unwrap_or(1.27);
            let seed =
                format!("kicad-schematic-text|{text}|{}|{}|{rotation}", position.x, position.y);
            Ok(SheetGraphic::Text {
                id: by_position(seed),
                text,
                position,
                rotation,
                font_size,
                preserved: preserved_children(node, &["at", "uuid"]),
            })
        }
        "text_box" => {
            let items = node.items().unwrap_or_default();
            let text = items.get(1).and_then(SExpr::atom).unwrap_or_default().to_string();
            let (position, rotation) = parse_at(node)?;
            let size = node
                .child("size")
                .map(|size| {
                    Ok::<Point, ParseError>(Point::new(
                        number_at(size, 1, "text box width")?,
                        number_at(size, 2, "text box height")?,
                    ))
                })
                .transpose()?
                .unwrap_or_else(|| Point::new(0.0, 0.0));
            let font_size = node
                .child("effects")
                .and_then(|effects| effects.iter().find(|item| item.head() == Some("font")))
                .and_then(|font| SExpr::items(font))
                .and_then(|font| font.iter().find(|item| item.head() == Some("size")))
                .and_then(SExpr::items)
                .and_then(|size| size.get(1))
                .and_then(SExpr::atom)
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|value| value.is_finite() && *value > 0.0)
                .unwrap_or(1.27);
            let seed =
                format!("kicad-schematic-text-box|{text}|{}|{}|{rotation}", position.x, position.y);
            Ok(SheetGraphic::TextBox {
                id: by_position(seed),
                text,
                position,
                size,
                rotation,
                font_size,
                width,
                fill,
                preserved: preserved_children(node, &["at", "size", "uuid"]),
            })
        }
        "table" => parse_sheet_table(node),
        "image" => {
            let (position, rotation) = parse_at(node)?;
            let scale = node
                .child("scale")
                .and_then(|scale| number_at(scale, 1, "image scale").ok())
                .filter(|scale| scale.is_finite() && *scale > 0.0)
                .unwrap_or(1.0);
            let data = node
                .child("data")
                .map(|items| items.iter().skip(1).filter_map(SExpr::atom).collect::<String>())
                .unwrap_or_default();
            let seed = format!(
                "kicad-schematic-image|{}|{}|{scale}|{rotation}|{}",
                position.x,
                position.y,
                data.len()
            );
            Ok(SheetGraphic::Image {
                id: by_position(seed),
                position,
                scale,
                rotation,
                data,
                preserved: preserved_children(node, &["at", "scale", "uuid", "data"]),
            })
        }
        other => Err(ParseError::Unsupported(format!("unsupported sheet graphic '{other}'"))),
    }
}

fn parse_table_bool(group: Option<&[SExpr]>, key: &str, default: bool) -> bool {
    group
        .and_then(|group| group.iter().find(|item| item.head() == Some(key)))
        .and_then(SExpr::items)
        .and_then(|items| items.get(1))
        .and_then(SExpr::atom)
        .map(|value| matches!(value, "yes" | "true" | "1"))
        .unwrap_or(default)
}

fn parse_sheet_table(node: &SExpr) -> Result<SheetGraphic, ParseError> {
    let child_items = |name: &str| -> Option<&[SExpr]> {
        node.items()?.iter().find(|item| item.head() == Some(name)).and_then(SExpr::items)
    };
    let mut column_widths = Vec::new();
    if let Some(widths) = node.child("column_widths") {
        for item in widths.iter().skip(1) {
            if let Some(value) = item.atom().and_then(|value| value.parse::<f64>().ok())
                && value.is_finite()
                && value > 0.0
            {
                column_widths.push(value);
            }
        }
    }
    let mut row_heights = Vec::new();
    if let Some(heights) = node.child("row_heights") {
        for item in heights.iter().skip(1) {
            if let Some(value) = item.atom().and_then(|value| value.parse::<f64>().ok())
                && value.is_finite()
                && value > 0.0
            {
                row_heights.push(value);
            }
        }
    }
    if column_widths.is_empty() || row_heights.is_empty() {
        return Err(ParseError::Unsupported("table has no columns or rows".to_string()));
    }
    let mut cells = Vec::new();
    let mut position = Point::default();
    if let Some(cells_node) = node.child("cells") {
        for child in cells_node.iter().skip(1) {
            if child.head() != Some("table_cell") {
                continue;
            }
            let text = child
                .items()
                .and_then(|items| items.get(1))
                .and_then(SExpr::atom)
                .unwrap_or_default()
                .to_string();
            if cells.is_empty() {
                let (at, _) = parse_at(child).unwrap_or_default();
                position = at;
            }
            let (col_span, row_span) = match child.child("span") {
                Some(items) => (
                    items.get(1).and_then(SExpr::atom).and_then(|v| v.parse().ok()).unwrap_or(1),
                    items.get(2).and_then(SExpr::atom).and_then(|v| v.parse().ok()).unwrap_or(1),
                ),
                None => (1, 1),
            };
            let rotation = parse_at(child).map(|(_, rotation)| rotation).unwrap_or(0.0);
            let font_size = child
                .child("effects")
                .and_then(|effects| effects.iter().find(|item| item.head() == Some("font")))
                .and_then(|font| font.child("size"))
                .and_then(|size| size.get(1))
                .and_then(SExpr::atom)
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|value| value.is_finite() && *value > 0.0)
                .unwrap_or(1.27);
            cells.push(core::sheet::SheetTableCell {
                text,
                col_span,
                row_span,
                rotation,
                font_size,
            });
        }
    }
    let expected = column_widths.len().saturating_mul(row_heights.len());
    if cells.is_empty() {
        return Err(ParseError::Unsupported("table has no cells".to_string()));
    }
    cells.resize_with(expected, core::sheet::SheetTableCell::default);
    let border = child_items("border");
    let separators = child_items("separators");
    let stroke_width = |group: Option<&[SExpr]>| -> f64 {
        group
            .and_then(|group| group.iter().find(|item| item.head() == Some("stroke")))
            .and_then(SExpr::items)
            .and_then(|stroke| stroke.iter().find(|item| item.head() == Some("width")))
            .and_then(SExpr::items)
            .and_then(|width| width.get(1))
            .and_then(SExpr::atom)
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value >= 0.0)
            .unwrap_or(0.0)
    };
    let border_width = stroke_width(border);
    let separator_width = stroke_width(separators);
    let id = parse_uuid(node).unwrap_or_else(|| {
        Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!(
                "kicad-schematic-table|{}|{}|{}|{}",
                position.x,
                position.y,
                column_widths.len(),
                row_heights.len()
            )
            .as_bytes(),
        )
    });
    Ok(SheetGraphic::Table {
        id,
        position,
        column_widths,
        row_heights,
        cells,
        border_external: parse_table_bool(border, "external", true),
        border_header: parse_table_bool(border, "header", true),
        separator_rows: parse_table_bool(separators, "rows", true),
        separator_cols: parse_table_bool(separators, "cols", true),
        border_width,
        separator_width,
        preserved: preserved_children(
            node,
            &["uuid", "cells", "column_widths", "row_heights", "border", "separators"],
        ),
    })
}

fn parse_sheet_group(node: &SExpr) -> Result<core::sheet::SheetGroup, ParseError> {
    let name = node
        .items()
        .and_then(|items| items.get(1))
        .and_then(SExpr::atom)
        .unwrap_or_default()
        .to_string();
    let id = parse_uuid(node).unwrap_or_else(|| {
        Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("kicad-schematic-group|{name}|{}", node.to_source()).as_bytes(),
        )
    });
    let members = node
        .child("members")
        .map(|members| {
            members
                .iter()
                .skip(1)
                .filter_map(SExpr::atom)
                .filter_map(|value| Uuid::parse_str(value).ok())
                .collect()
        })
        .unwrap_or_default();
    Ok(core::sheet::SheetGroup { id, name, members })
}

fn write_sheet_group(output: &mut String, group: &core::sheet::SheetGroup) {
    let _ = write!(
        output,
        "  (group {} (uuid {}) (members",
        quote(&group.name),
        quote(&group.id.to_string())
    );
    for member in &group.members {
        let _ = write!(output, " {}", quote(&member.to_string()));
    }
    output.push_str("))\n");
}

fn parse_junction(node: &SExpr) -> Result<Junction, ParseError> {
    let (position, _) = parse_at(node)?;
    let id = parse_uuid(node).unwrap_or_else(|| {
        Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("kicad-schematic-junction|{}|{}", position.x, position.y).as_bytes(),
        )
    });
    Ok(Junction { id, position, preserved: preserved_children(node, &["at", "uuid"]) })
}

fn parse_no_connect(node: &SExpr) -> Result<NoConnect, ParseError> {
    let (position, _) = parse_at(node)?;
    let id = parse_uuid(node).unwrap_or_else(|| {
        Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("kicad-schematic-no-connect|{}|{}", position.x, position.y).as_bytes(),
        )
    });
    Ok(NoConnect { id, position, preserved: preserved_children(node, &["at", "uuid"]) })
}

fn parse_label(node: &SExpr, head: &str) -> Result<Label, ParseError> {
    let items = node.items().unwrap_or_default();
    let name = items.get(1).and_then(SExpr::atom).unwrap_or_default().to_string();
    let (position, rotation) = parse_at(node)?;
    let id = parse_uuid(node).unwrap_or_else(|| {
        Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("kicad-schematic-label|{head}|{name}|{}|{}|{rotation}", position.x, position.y)
                .as_bytes(),
        )
    });
    Ok(Label {
        id,
        name,
        label_type: match head {
            "global_label" => LabelType::Global,
            "hierarchical_label" => LabelType::Hierarchical,
            _ => LabelType::Local,
        },
        position: LabelPosition { x: position.x, y: position.y, rotation },
        preserved: preserved_children(node, &["at", "uuid"]),
    })
}

/// Sheet-path nodes of an `(instances ...)` list, paired with their project.
///
/// Accepts the KiCad `(project "name" (path "..." ...))` shape and a bare
/// `(path "..." ...)` shape with an empty project name.
fn instance_path_nodes(instances: &[SExpr]) -> Vec<(String, &SExpr)> {
    let mut nodes = Vec::new();
    for child in instances.iter().skip(1) {
        match child.head() {
            Some("project") => {
                let project = child
                    .items()
                    .and_then(|items| items.get(1))
                    .and_then(SExpr::atom)
                    .unwrap_or_default()
                    .to_string();
                for path in child.items().unwrap_or_default().iter().skip(1) {
                    if path.head() == Some("path") {
                        nodes.push((project.clone(), path));
                    }
                }
            }
            Some("path") => nodes.push((String::new(), child)),
            _ => {}
        }
    }
    nodes
}

fn instance_path_text(path_node: &SExpr) -> Option<&str> {
    path_node
        .items()
        .and_then(|items| items.get(1))
        .and_then(SExpr::atom)
        .filter(|path| !path.is_empty())
}

fn instance_preserved_children(path_node: &SExpr, typed: &[&str]) -> Vec<PreservedNode> {
    path_node
        .items()
        .unwrap_or_default()
        .iter()
        .skip(1)
        .filter(|child| !child.head().is_some_and(|head| typed.contains(&head)))
        .filter_map(preserved_node)
        .collect()
}

fn parse_component_instance_references(node: &SExpr) -> Vec<SymbolInstanceReference> {
    let Some(instances) = node.child("instances") else {
        return Vec::new();
    };
    let mut references = Vec::new();
    for (project, path_node) in instance_path_nodes(instances) {
        let Some(path) = instance_path_text(path_node) else {
            continue;
        };
        let Some(reference) = path_node
            .child("reference")
            .and_then(|items| items.get(1))
            .and_then(SExpr::atom)
            .filter(|reference| !reference.is_empty())
        else {
            continue;
        };
        let unit = path_node
            .child("unit")
            .and_then(|items| items.get(1))
            .and_then(SExpr::atom)
            .and_then(|value| value.parse::<u32>().ok());
        references.push(SymbolInstanceReference {
            project,
            path: path.to_string(),
            reference: reference.to_string(),
            unit,
            preserved: instance_preserved_children(path_node, &["reference", "unit"]),
        });
    }
    references
}

fn parse_sheet_instance_pages(node: &SExpr) -> Vec<SheetInstancePage> {
    let Some(instances) = node.child("instances") else {
        return Vec::new();
    };
    let mut pages = Vec::new();
    for (project, path_node) in instance_path_nodes(instances) {
        let Some(path) = instance_path_text(path_node) else {
            continue;
        };
        let Some(page) = path_node
            .child("page")
            .and_then(|items| items.get(1))
            .and_then(SExpr::atom)
            .and_then(|value| value.parse::<u32>().ok())
            .filter(|page| *page > 0)
        else {
            continue;
        };
        pages.push(SheetInstancePage {
            project,
            path: path.to_string(),
            page,
            preserved: instance_preserved_children(path_node, &["page"]),
        });
    }
    pages
}

fn parse_sheet(node: &SExpr, parent: Uuid) -> Result<Sheet, ParseError> {
    let (position, _) = parse_at(node)?;
    let size = node
        .child("size")
        .map(|size| {
            Ok::<Point, ParseError>(Point::new(
                number_at(size, 1, "sheet width")?,
                number_at(size, 2, "sheet height")?,
            ))
        })
        .transpose()?
        .unwrap_or_else(|| Point::new(0.0, 0.0));
    let mut name = String::new();
    let mut file_name = String::new();
    for property in
        node.items().unwrap_or_default().iter().filter(|item| item.head() == Some("property"))
    {
        let values = property.items().unwrap_or_default();
        match values.get(1).and_then(SExpr::atom) {
            Some("Sheetname") => {
                name = values.get(2).and_then(SExpr::atom).unwrap_or_default().to_string();
            }
            Some("Sheetfile") => {
                file_name = values.get(2).and_then(SExpr::atom).unwrap_or_default().to_string();
            }
            _ => {}
        }
    }
    let id = parse_uuid(node).unwrap_or_else(|| {
        Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("kicad-schematic-sheet|{}|{}|{}", position.x, position.y, file_name).as_bytes(),
        )
    });
    let instance_pages = parse_sheet_instance_pages(node);
    let page_number = instance_pages.first().map(|entry| entry.page);
    let mut pins = Vec::new();
    for child in node.items().unwrap_or_default().iter().skip(1) {
        if child.head() != Some("pin") {
            continue;
        }
        let items = child.items().unwrap_or_default();
        let pin_name = items.get(1).and_then(SExpr::atom).unwrap_or_default().to_string();
        let electrical_type =
            super::pin_type(items.get(2).and_then(SExpr::atom).unwrap_or_default());
        let (pin_position, rotation) = parse_at(child)?;
        let effects = child.child("effects").unwrap_or_default();
        let (font_size, justify) = parse_text_effects(effects);
        let ordinal = pins.len();
        let pin_id = parse_uuid(child).unwrap_or_else(|| {
            Uuid::new_v5(
                &Uuid::NAMESPACE_OID,
                format!(
                    "kicad-schematic-sheet-pin|{id}|{ordinal}|{pin_name}|{}|{}|{rotation}",
                    pin_position.x, pin_position.y
                )
                .as_bytes(),
            )
        });
        pins.push(SheetPin {
            id: pin_id,
            name: pin_name,
            electrical_type,
            position: pin_position,
            rotation,
            font_size,
            justify_left: justify[0],
            justify_right: justify[1],
        });
    }
    Ok(Sheet {
        id,
        name: if name.is_empty() { "Sheet".to_string() } else { name },
        parent: Some(parent),
        file_name,
        position,
        size,
        pins,
        page_number,
        instance_pages,
        preserved: preserved_children(node, &["at", "size", "uuid", "instances"]),
        ..Sheet::default()
    })
}

fn write_component(output: &mut String, component: &Component) -> Result<(), ParseError> {
    if component.library_id.is_empty() {
        return Err(ParseError::Unsupported(format!(
            "component '{}' has no library_id",
            component.reference_designator
        )));
    }
    let _ = writeln!(
        output,
        "  (symbol (lib_id {}) (at {} {} {}) (unit {})",
        quote(&component.library_id),
        number(component.placement.position.x),
        number(component.placement.position.y),
        number(component.placement.rotation),
        component.placement.unit.max(1)
    );
    if component.placement.body_style != 1 {
        let _ = writeln!(output, "    (convert {})", component.placement.body_style);
    }
    if let Some(mirror) = component.placement.mirror {
        let _ = writeln!(
            output,
            "    (mirror {})",
            match mirror {
                ComponentMirror::X => "x",
                ComponentMirror::Y => "y",
            }
        );
    }

    let has_preserved_properties = has_head(&component.preserved, "property");
    let mut emitted_properties = vec![false; component.properties.len()];
    let mut property_occurrences = BTreeMap::<String, usize>::new();
    for node in &component.preserved {
        match node.head.as_str() {
            "lib_id" | "at" | "unit" | "mirror" | "convert" | "uuid" => {}
            "property" => {
                write_preserved_component_property(
                    output,
                    node,
                    component,
                    &mut emitted_properties,
                    &mut property_occurrences,
                )?;
            }
            "instances" => {
                if component.instance_references.is_empty() {
                    write_rewritten_reference_node(
                        output,
                        &node.source,
                        &component.reference_designator,
                        4,
                    )?;
                } else {
                    write_rewritten_instance_node(output, &node.source, component, 4)?;
                }
            }
            _ => write_node(output, &node.source, 4),
        }
    }

    for (index, property) in component.properties.iter().enumerate() {
        if !emitted_properties[index] {
            write_generated_component_property(output, component, index, property);
        }
    }
    if !has_preserved_properties
        && !component.properties.iter().any(|property| property.name == "Reference")
    {
        let _ = writeln!(
            output,
            "    (property \"Reference\" {} (at 0 0 0) (effects (font (size 1.27 1.27))))",
            quote(&component.reference_designator)
        );
    }
    if !has_head(&component.preserved, "instances") && !component.instance_references.is_empty() {
        write_instances_block(
            output,
            &component.instance_references,
            component.placement.unit.max(1),
            4,
        );
    }
    let _ = writeln!(output, "    (uuid {})", quote(&component.id.to_string()));
    output.push_str("  )\n");
    Ok(())
}

fn write_preserved_component_property(
    output: &mut String,
    preserved: &PreservedNode,
    component: &Component,
    emitted_properties: &mut [bool],
    property_occurrences: &mut BTreeMap<String, usize>,
) -> Result<(), ParseError> {
    let mut expression = parse_document(&preserved.source)?;
    let name = expression
        .items()
        .filter(|items| items.len() >= 3)
        .and_then(|items| items[1].atom())
        .map(str::to_string);
    let has_value =
        expression.items().and_then(|items| items.get(2)).and_then(SExpr::atom).is_some();
    let (Some(name), true) = (name, has_value) else {
        write_node(output, &preserved.source, 4);
        return Ok(());
    };

    let occurrence = property_occurrences.entry(name.clone()).or_insert(0);
    let placement = component
        .property_placements
        .iter()
        .filter(|placement| placement.name == name)
        .nth(*occurrence);
    *occurrence += 1;

    let property_index = component
        .properties
        .iter()
        .enumerate()
        .find(|(index, property)| !emitted_properties[*index] && property.name == name)
        .map(|(index, _)| index);
    let Some(property_index) = property_index else {
        // A removed custom field is not resurrected from preserved source.
        return Ok(());
    };
    let property = &component.properties[property_index];
    merge_component_property_source(&mut expression, Some(property), placement);
    emitted_properties[property_index] = true;
    write_node(output, &expression.to_source(), 4);
    Ok(())
}

fn merge_component_property_source(
    expression: &mut SExpr,
    property: Option<&ComponentProperty>,
    placement: Option<&ComponentPropertyPlacement>,
) {
    let SExpr::List(items) = expression else {
        return;
    };
    if let Some(property) = property {
        if items[1].atom() != Some(property.name.as_str()) {
            items[1] = SExpr::Quoted(property.name.clone());
        }
        if items[2].atom() != Some(property.value.as_str()) {
            items[2] = SExpr::Quoted(property.value.clone());
        }
    }

    let Some(placement) = placement else {
        return;
    };
    let had_top_level_hide = items.iter().any(|item| item.head() == Some("hide"));
    items.retain(|item| item.head() != Some("hide"));
    match items.iter_mut().find(|item| item.head() == Some("at")) {
        Some(SExpr::List(at_items)) => {
            while at_items.len() < 4 {
                at_items.push(SExpr::Atom("0".to_string()));
            }
            if at_items[1].atom().and_then(|value| value.parse::<f64>().ok())
                != Some(placement.position.x)
            {
                at_items[1] = SExpr::Atom(number(placement.position.x));
            }
            if at_items[2].atom().and_then(|value| value.parse::<f64>().ok())
                != Some(placement.position.y)
            {
                at_items[2] = SExpr::Atom(number(placement.position.y));
            }
            if at_items[3].atom().and_then(|value| value.parse::<f64>().ok())
                != Some(placement.rotation)
            {
                at_items[3] = SExpr::Atom(number(placement.rotation));
            }
        }
        _ => items.push(SExpr::List(vec![
            SExpr::Atom("at".to_string()),
            SExpr::Atom(number(placement.position.x)),
            SExpr::Atom(number(placement.position.y)),
            SExpr::Atom(number(placement.rotation)),
        ])),
    }
    items.retain(|item| item.head() != Some("show_name"));
    if placement.show_name {
        items.push(SExpr::List(vec![
            SExpr::Atom("show_name".to_string()),
            SExpr::Atom("yes".to_string()),
        ]));
    }
    let effects_index = match items.iter().position(|item| item.head() == Some("effects")) {
        Some(index) => index,
        None => {
            items.push(SExpr::List(vec![SExpr::Atom("effects".to_string())]));
            items.len() - 1
        }
    };
    let SExpr::List(effects) = &mut items[effects_index] else {
        return;
    };
    set_effects_font_size(effects, placement.font_size);
    let mut justify = Vec::new();
    if placement.justify_left {
        justify.push("left");
    }
    if placement.justify_right {
        justify.push("right");
    }
    if placement.justify_top {
        justify.push("top");
    }
    if placement.justify_bottom {
        justify.push("bottom");
    }
    set_effects_justify(effects, &justify);
    set_effects_font_style(effects, placement.italic, placement.bold);
    effects.retain(|item| item.atom() != Some("hide") && item.head() != Some("hide"));
    if !placement.visible {
        if had_top_level_hide {
            items.push(SExpr::List(vec![
                SExpr::Atom("hide".to_string()),
                SExpr::Atom("yes".to_string()),
            ]));
        } else {
            effects.push(SExpr::Atom("hide".to_string()));
        }
    }
}

/// Set or clear the italic and bold flags inside the `(font ...)` item list.
fn set_effects_font_style(effects: &mut Vec<SExpr>, italic: bool, bold: bool) {
    let font_index = match effects.iter().position(|item| item.head() == Some("font")) {
        Some(index) => index,
        None => {
            if !italic && !bold {
                return;
            }
            effects.push(SExpr::List(vec![SExpr::Atom("font".to_string())]));
            effects.len() - 1
        }
    };
    let SExpr::List(font) = &mut effects[font_index] else {
        return;
    };
    font.retain(|item| item.atom() != Some("italic") && item.atom() != Some("bold"));
    if italic {
        font.push(SExpr::Atom("italic".to_string()));
    }
    if bold {
        font.push(SExpr::Atom("bold".to_string()));
    }
}

/// Ensure a font size in an `(effects ...)` item list.
fn set_effects_font_size(effects: &mut Vec<SExpr>, font_size: f64) {
    let font_index = match effects.iter().position(|item| item.head() == Some("font")) {
        Some(index) => index,
        None => {
            effects.push(SExpr::List(vec![SExpr::Atom("font".to_string())]));
            effects.len() - 1
        }
    };
    let SExpr::List(font) = &mut effects[font_index] else {
        return;
    };
    match font.iter_mut().find(|item| item.head() == Some("size")) {
        Some(SExpr::List(size)) => {
            while size.len() < 3 {
                size.push(SExpr::Atom(number(font_size)));
            }
            size[1] = SExpr::Atom(number(font_size));
            size[2] = SExpr::Atom(number(font_size));
        }
        _ => font.push(SExpr::List(vec![
            SExpr::Atom("size".to_string()),
            SExpr::Atom(number(font_size)),
            SExpr::Atom(number(font_size)),
        ])),
    }
}

/// Replace the justification tokens in an `(effects ...)` item list.
fn set_effects_justify(effects: &mut Vec<SExpr>, tokens: &[&str]) {
    let index = effects.iter().position(|item| item.head() == Some("justify"));
    if tokens.is_empty() {
        if let Some(index) = index {
            effects.remove(index);
        }
        return;
    }
    let justify = SExpr::List(
        std::iter::once(SExpr::Atom("justify".to_string()))
            .chain(tokens.iter().map(|token| SExpr::Atom((*token).to_string())))
            .collect(),
    );
    match index {
        Some(index) => effects[index] = justify,
        None => effects.push(justify),
    }
}

fn rewrite_reference_lists(expression: &mut SExpr, reference: &str) {
    if let SExpr::List(items) = expression {
        if items.first().and_then(SExpr::atom) == Some("reference") && items.len() >= 2 {
            if items[1].atom() != Some(reference) {
                items[1] = SExpr::Quoted(reference.to_string());
            }
            return;
        }
        for item in items {
            rewrite_reference_lists(item, reference);
        }
    }
}

fn write_rewritten_reference_node(
    output: &mut String,
    source: &str,
    reference: &str,
    indent: usize,
) -> Result<(), ParseError> {
    let mut expression = parse_document(source)?;
    rewrite_reference_lists(&mut expression, reference);
    write_node(output, &expression.to_source(), indent);
    Ok(())
}

/// Rewrite every `(path ... (reference ...))` record from the instance table.
///
/// Paths without a table entry keep the component reference. This keeps the
/// preserved `(instances ...)` formatting and unknown children intact.
fn rewrite_instance_references(expression: &mut SExpr, component: &Component) {
    if let SExpr::List(items) = expression {
        if items.first().and_then(SExpr::atom) == Some("path") {
            let path = items.get(1).and_then(SExpr::atom).unwrap_or_default().to_string();
            // A single-path table mirrors the symbol Reference. Only a shared
            // file with several instances keeps per-path references.
            let reference = if component.instance_references.len() <= 1 {
                component.reference_designator.clone()
            } else {
                component
                    .instance_reference(&path)
                    .unwrap_or(component.reference_designator.as_str())
                    .to_string()
            };
            rewrite_reference_lists(expression, &reference);
            return;
        }
        for item in items {
            rewrite_instance_references(item, component);
        }
    }
}

fn write_rewritten_instance_node(
    output: &mut String,
    source: &str,
    component: &Component,
    indent: usize,
) -> Result<(), ParseError> {
    let mut expression = parse_document(source)?;
    rewrite_instance_references(&mut expression, component);
    write_node(output, &expression.to_source(), indent);
    Ok(())
}

fn write_instances_block(
    output: &mut String,
    entries: &[SymbolInstanceReference],
    fallback_unit: u32,
    indent: usize,
) {
    let pad = " ".repeat(indent);
    let mut projects: Vec<(&str, Vec<&SymbolInstanceReference>)> = Vec::new();
    for entry in entries {
        match projects.iter_mut().find(|(project, _)| *project == entry.project) {
            Some((_, list)) => list.push(entry),
            None => projects.push((entry.project.as_str(), vec![entry])),
        }
    }
    let _ = writeln!(output, "{pad}(instances");
    for (project, list) in projects {
        let _ = writeln!(output, "{pad}  (project {}", quote(project));
        for entry in list {
            let unit = entry.unit.unwrap_or(fallback_unit);
            let mut line = format!(
                "{pad}    (path {} (reference {}) (unit {}",
                quote(&entry.path),
                quote(&entry.reference),
                unit
            );
            for node in &entry.preserved {
                let _ = write!(line, " {}", node.source);
            }
            line.push_str("))");
            let _ = writeln!(output, "{line}");
        }
        let _ = writeln!(output, "{pad}  )");
    }
    let _ = writeln!(output, "{pad})");
}

fn write_symbol_instances_node(
    output: &mut String,
    source: &str,
    components: &[Component],
) -> Result<(), ParseError> {
    let mut expression = parse_document(source)?;
    rewrite_symbol_instance_references(&mut expression, components);
    write_node(output, &expression.to_source(), 2);
    Ok(())
}

fn rewrite_symbol_instance_references(expression: &mut SExpr, components: &[Component]) {
    if let SExpr::List(items) = expression {
        if items.first().and_then(SExpr::atom) == Some("path") {
            if let Some(path) = items.get(1).and_then(SExpr::atom) {
                if let Some(component) = components.iter().find(|component| {
                    let id = component.id.to_string();
                    path == id || path.ends_with(&format!("/{id}"))
                }) {
                    let reference = component.reference_designator.clone();
                    rewrite_reference_lists(expression, &reference);
                }
            }
            return;
        }
        for item in items {
            rewrite_symbol_instance_references(item, components);
        }
    }
}

fn write_generated_component_property(
    output: &mut String,
    component: &Component,
    index: usize,
    property: &ComponentProperty,
) {
    let occurrence = component.properties[..index]
        .iter()
        .filter(|earlier| earlier.name == property.name)
        .count();
    let placement = component
        .property_placements
        .iter()
        .filter(|placement| placement.name == property.name)
        .nth(occurrence);
    let Some(placement) = placement else {
        let _ = writeln!(
            output,
            "    (property {} {} (at 0 0 0) (effects (font (size 1.27 1.27))))",
            quote(&property.name),
            quote(&property.value)
        );
        return;
    };
    let mut justify = String::new();
    if placement.justify_left {
        justify.push_str(" left");
    }
    if placement.justify_right {
        justify.push_str(" right");
    }
    if placement.justify_top {
        justify.push_str(" top");
    }
    if placement.justify_bottom {
        justify.push_str(" bottom");
    }
    let hide = if placement.visible { "" } else { " hide" };
    let style = format!(
        "{}{}",
        if placement.italic { " italic" } else { "" },
        if placement.bold { " bold" } else { "" }
    );
    let effects = if justify.is_empty() {
        format!("(effects (font (size {0} {0}){1}){2}) ", number(placement.font_size), style, hide)
    } else {
        format!(
            "(effects (font (size {0} {0}){1}) (justify{2}){3}) ",
            number(placement.font_size),
            style,
            justify,
            hide
        )
    };
    let show_name = if placement.show_name { " (show_name yes)" } else { "" };
    let _ = writeln!(
        output,
        "    (property {} {} (at {} {} {}){} {})",
        quote(&property.name),
        quote(&property.value),
        number(placement.position.x),
        number(placement.position.y),
        number(placement.rotation),
        show_name,
        effects.trim_end()
    );
}

fn write_wire(output: &mut String, wire: &Wire) {
    let _ = write!(output, "  (wire (pts");
    for point in &wire.points {
        let _ = write!(output, " (xy {} {})", number(point.x), number(point.y));
    }
    output.push(')');
    for node in &wire.preserved {
        if !matches!(node.head.as_str(), "pts" | "uuid") {
            output.push(' ');
            output.push_str(&node.source);
        }
    }
    let _ = write!(output, " (uuid {})", quote(&wire.id.to_string()));
    output.push_str(")\n");
}

fn write_preserved_children(output: &mut String, nodes: &[PreservedNode], skip: &[&str]) {
    for node in nodes {
        if !skip.contains(&node.head.as_str()) {
            output.push(' ');
            output.push_str(&node.source);
        }
    }
}

fn write_bus(output: &mut String, bus: &Bus) {
    let _ = write!(output, "  (bus (pts");
    for point in &bus.points {
        let _ = write!(output, " (xy {} {})", number(point.x), number(point.y));
    }
    output.push(')');
    write_preserved_children(output, &bus.preserved, &["pts", "uuid"]);
    let _ = write!(output, " (uuid {})", quote(&bus.id.to_string()));
    output.push_str(")\n");
}

fn write_bus_alias(output: &mut String, alias: &BusAlias) {
    let _ = write!(output, "  (bus_alias {} (members", quote(&alias.name));
    for member in &alias.members {
        let _ = write!(output, " {}", quote(member));
    }
    output.push(')');
    write_preserved_children(output, &alias.preserved, &["members"]);
    output.push_str(")\n");
}

fn write_bus_entry(output: &mut String, entry: &BusEntry) {
    let _ = write!(
        output,
        "  (bus_entry (at {} {}) (size {} {})",
        number(entry.position.x),
        number(entry.position.y),
        number(entry.size.x),
        number(entry.size.y)
    );
    write_preserved_children(output, &entry.preserved, &["at", "size", "uuid"]);
    let _ = write!(output, " (uuid {})", quote(&entry.id.to_string()));
    output.push_str(")\n");
}

fn write_directive_label(output: &mut String, label: &DirectiveLabel) {
    let _ = write!(
        output,
        "  (directive_label {} (length {}) (shape {}) (at {} {} {})",
        quote(&label.text),
        number(label.length.max(0.0)),
        label.shape,
        number(label.position.x),
        number(label.position.y),
        number(label.rotation)
    );
    write_preserved_children(
        output,
        &label.preserved,
        &["length", "shape", "at", "uuid", "property"],
    );
    if !has_head(&label.preserved, "effects") {
        let _ = write!(
            output,
            " (effects (font (size {0} {0})) (justify left bottom))",
            number(label.font_size.max(0.1))
        );
    }
    let _ = write!(output, " (uuid {})", quote(&label.id.to_string()));
    for field in &label.fields {
        let _ = write!(output, " (property {} {}", quote(&field.name), quote(&field.value));
        if field.preserved.is_empty() {
            let _ = write!(
                output,
                " (at {0} {1} {2}) (effects (font (size {3} {3}))) (justify left)",
                number(label.position.x),
                number(label.position.y),
                number(label.rotation),
                number(label.font_size.max(0.1))
            );
        } else {
            for node in &field.preserved {
                output.push(' ');
                output.push_str(&node.source);
            }
        }
        output.push(')');
    }
    output.push_str(")\n");
}

fn write_rule_area(output: &mut String, area: &RuleArea) {
    let bool_token = |value: bool| if value { "yes" } else { "no" };
    let _ = writeln!(
        output,
        "  (rule_area (exclude_from_sim {}) (in_bom {}) (on_board {}) (dnp {})",
        bool_token(area.exclude_from_sim),
        bool_token(area.in_bom),
        bool_token(area.on_board),
        bool_token(area.dnp)
    );
    output.push_str("    (polyline (pts");
    for point in &area.points {
        let _ = write!(output, " (xy {} {})", number(point.x), number(point.y));
    }
    let _ = writeln!(
        output,
        ")\n      (stroke (width {}) (type {}))",
        number(area.width.max(0.0)),
        area.stroke_type
    );
    let _ = writeln!(
        output,
        "      (fill (type {}))\n      (uuid {})\n    )\n  )",
        if area.fill { "outline" } else { "none" },
        quote(&area.id.to_string())
    );
    for node in &area.preserved {
        output.push_str("  ");
        output.push_str(&node.source);
        output.push('\n');
    }
}

fn write_graphic_style(output: &mut String, width: f64, fill: bool, preserved: &[PreservedNode]) {
    if !has_head(preserved, "stroke") {
        let _ = write!(output, " (stroke (width {}) (type default))", number(width.max(0.0)));
    }
    if !has_head(preserved, "fill") {
        let fill_type = if fill { "outline" } else { "none" };
        let _ = write!(output, " (fill (type {fill_type}))");
    }
}

fn write_sheet_graphic(output: &mut String, graphic: &SheetGraphic) {
    match graphic {
        SheetGraphic::Polyline { points, width, fill, preserved, .. } => {
            let _ = write!(output, "  (polyline (pts");
            for point in points {
                let _ = write!(output, " (xy {} {})", number(point.x), number(point.y));
            }
            output.push(')');
            write_graphic_style(output, *width, *fill, preserved);
            write_preserved_children(output, preserved, &["pts", "uuid"]);
            let id = graphic.id();
            let _ = write!(output, " (uuid {})", quote(&id.to_string()));
            output.push_str(")\n");
        }
        SheetGraphic::Bezier { points, width, fill, preserved, .. } => {
            let _ = write!(output, "  (bezier (pts");
            for point in points {
                let _ = write!(output, " (xy {} {})", number(point.x), number(point.y));
            }
            output.push(')');
            write_graphic_style(output, *width, *fill, preserved);
            write_preserved_children(output, preserved, &["pts", "uuid"]);
            let id = graphic.id();
            let _ = write!(output, " (uuid {})", quote(&id.to_string()));
            output.push_str(")\n");
        }
        SheetGraphic::Rectangle { start, end, width, fill, preserved, .. } => {
            let _ = write!(
                output,
                "  (rectangle (start {} {}) (end {} {})",
                number(start.x),
                number(start.y),
                number(end.x),
                number(end.y)
            );
            write_graphic_style(output, *width, *fill, preserved);
            write_preserved_children(output, preserved, &["start", "end", "uuid"]);
            let id = graphic.id();
            let _ = write!(output, " (uuid {})", quote(&id.to_string()));
            output.push_str(")\n");
        }
        SheetGraphic::Circle { center, radius, width, fill, preserved, .. } => {
            let _ = write!(
                output,
                "  (circle (center {} {}) (radius {})",
                number(center.x),
                number(center.y),
                number(*radius)
            );
            write_graphic_style(output, *width, *fill, preserved);
            write_preserved_children(output, preserved, &["center", "radius", "uuid"]);
            let id = graphic.id();
            let _ = write!(output, " (uuid {})", quote(&id.to_string()));
            output.push_str(")\n");
        }
        SheetGraphic::Arc { start, mid, end, width, fill, preserved, .. } => {
            let _ = write!(
                output,
                "  (arc (start {} {}) (mid {} {}) (end {} {})",
                number(start.x),
                number(start.y),
                number(mid.x),
                number(mid.y),
                number(end.x),
                number(end.y)
            );
            write_graphic_style(output, *width, *fill, preserved);
            write_preserved_children(output, preserved, &["start", "mid", "end", "uuid"]);
            let id = graphic.id();
            let _ = write!(output, " (uuid {})", quote(&id.to_string()));
            output.push_str(")\n");
        }
        SheetGraphic::Text { text, position, rotation, font_size, preserved, .. } => {
            let _ = write!(
                output,
                "  (text {} (at {} {} {})",
                quote(text),
                number(position.x),
                number(position.y),
                number(*rotation)
            );
            if !has_head(preserved, "effects") {
                let _ = write!(output, " (effects (font (size {0} {0})))", number(*font_size));
            }
            write_preserved_children(output, preserved, &["at", "uuid"]);
            let id = graphic.id();
            let _ = write!(output, " (uuid {})", quote(&id.to_string()));
            output.push_str(")\n");
        }
        SheetGraphic::TextBox {
            text,
            position,
            size,
            rotation,
            font_size,
            width,
            fill,
            preserved,
            ..
        } => {
            let _ = write!(
                output,
                "  (text_box {} (at {} {} {}) (size {} {})",
                quote(text),
                number(position.x),
                number(position.y),
                number(*rotation),
                number(size.x),
                number(size.y)
            );
            write_graphic_style(output, *width, *fill, preserved);
            if !has_head(preserved, "effects") {
                let _ = write!(output, " (effects (font (size {0} {0})))", number(*font_size));
            }
            write_preserved_children(output, preserved, &["at", "size", "uuid"]);
            let id = graphic.id();
            let _ = write!(output, " (uuid {})", quote(&id.to_string()));
            output.push_str(")\n");
        }
        SheetGraphic::Table {
            position,
            column_widths,
            row_heights,
            cells,
            border_external,
            border_header,
            separator_rows,
            separator_cols,
            border_width,
            separator_width,
            preserved,
            ..
        } => {
            let _ = writeln!(output, "  (table");
            let _ = writeln!(output, "    (column_count {})", column_widths.len());
            let yes_no = |value: bool| if value { "yes" } else { "no" };
            let _ = writeln!(output, "    (border");
            let _ = writeln!(output, "      (external {})", yes_no(*border_external));
            let _ = writeln!(output, "      (header {})", yes_no(*border_header));
            let _ =
                writeln!(output, "      (stroke (width {}) (type default))", number(*border_width));
            output.push_str("    )\n");
            let _ = writeln!(output, "    (separators");
            let _ = writeln!(output, "      (rows {})", yes_no(*separator_rows));
            let _ = writeln!(output, "      (cols {})", yes_no(*separator_cols));
            let _ = writeln!(
                output,
                "      (stroke (width {}) (type default))",
                number(*separator_width)
            );
            output.push_str("    )\n");
            let _ = write!(output, "    (column_widths");
            for width in column_widths {
                let _ = write!(output, " {}", number(*width));
            }
            output.push_str(")\n");
            let _ = write!(output, "    (row_heights");
            for height in row_heights {
                let _ = write!(output, " {}", number(*height));
            }
            output.push_str(")\n");
            let id = graphic.id();
            let _ = writeln!(output, "    (uuid {})", quote(&id.to_string()));
            for node in preserved {
                if !matches!(
                    node.head.as_str(),
                    "column_count"
                        | "border"
                        | "separators"
                        | "column_widths"
                        | "row_heights"
                        | "uuid"
                        | "cells"
                ) {
                    output.push_str("    ");
                    output.push_str(&node.source);
                    output.push('\n');
                }
            }
            output.push_str("    (cells\n");
            let columns = column_widths.len().max(1);
            for row in 0..row_heights.len() {
                let top: f64 = row_heights.iter().take(row).sum();
                for column in 0..columns {
                    let index = row * columns + column;
                    let Some(cell) = cells.get(index) else { continue };
                    let left: f64 = column_widths.iter().take(column).sum();
                    let span_cols = cell.col_span.max(1) as usize;
                    let span_rows = cell.row_span.max(1) as usize;
                    let width: f64 = column_widths.iter().skip(column).take(span_cols).sum();
                    let height: f64 = row_heights.iter().skip(row).take(span_rows).sum();
                    let cell_id =
                        Uuid::new_v5(&id, format!("kaicad-table-cell|{row}|{column}").as_bytes());
                    let _ = writeln!(output, "      (table_cell {}", quote(&cell.text));
                    let _ = writeln!(output, "        (exclude_from_sim no)");
                    let _ = writeln!(
                        output,
                        "        (at {} {} {})",
                        number(position.x + left),
                        number(position.y + top),
                        number(cell.rotation)
                    );
                    let _ = writeln!(output, "        (size {} {})", number(width), number(height));
                    output.push_str("        (margins 0.9525 0.9525 0.9525 0.9525)\n");
                    let _ = writeln!(output, "        (span {} {})", cell.col_span, cell.row_span);
                    output.push_str("        (fill (type none))\n");
                    let _ = writeln!(
                        output,
                        "        (effects (font (size {0} {0})) (justify left top))",
                        number(cell.font_size)
                    );
                    let _ = writeln!(output, "        (uuid {})", quote(&cell_id.to_string()));
                    output.push_str("      )\n");
                }
            }
            output.push_str("    )\n");
            output.push_str("  )\n");
        }
        SheetGraphic::Image { position, scale, rotation, data, preserved, .. } => {
            let _ = write!(output, "  (image (at {} {}", number(position.x), number(position.y));
            if *rotation != 0.0 {
                let _ = write!(output, " {}", number(*rotation));
            }
            output.push(')');
            if *scale != 1.0 {
                let _ = write!(output, " (scale {})", number(*scale));
            }
            write_preserved_children(output, preserved, &["at", "scale", "uuid", "data"]);
            let id = graphic.id();
            let _ = write!(output, " (uuid {}) (data {})", quote(&id.to_string()), quote(data));
            output.push_str(")\n");
        }
    }
}

fn write_junction(output: &mut String, junction: &Junction) {
    let _ = write!(
        output,
        "  (junction (at {} {})",
        number(junction.position.x),
        number(junction.position.y)
    );
    for node in &junction.preserved {
        if node.head != "at" && node.head != "uuid" {
            output.push(' ');
            output.push_str(&node.source);
        }
    }
    let _ = write!(output, " (uuid {})", quote(&junction.id.to_string()));
    output.push_str(")\n");
}

fn write_no_connect(output: &mut String, no_connect: &NoConnect) {
    let _ = write!(
        output,
        "  (no_connect (at {} {})",
        number(no_connect.position.x),
        number(no_connect.position.y)
    );
    for node in &no_connect.preserved {
        if node.head != "at" && node.head != "uuid" {
            output.push(' ');
            output.push_str(&node.source);
        }
    }
    let _ = write!(output, " (uuid {})", quote(&no_connect.id.to_string()));
    output.push_str(")\n");
}

fn write_label(output: &mut String, label: &Label) {
    let head = match label.label_type {
        LabelType::Global | LabelType::Power => "global_label",
        LabelType::Hierarchical => "hierarchical_label",
        LabelType::Local => "label",
    };
    let _ = write!(
        output,
        "  ({head} {} (at {} {} {})",
        quote(&label.name),
        number(label.position.x),
        number(label.position.y),
        number(label.position.rotation)
    );
    for node in &label.preserved {
        if node.head != "at" && node.head != "uuid" {
            output.push(' ');
            output.push_str(&node.source);
        }
    }
    let _ = write!(output, " (uuid {})", quote(&label.id.to_string()));
    output.push_str(")\n");
}

fn pin_type_keyword(pin_type: core::PinType) -> &'static str {
    match pin_type {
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
    }
}

/// Write the `(instances ...)` block of one sheet symbol.
///
/// The page table from the source wins. A sheet with only `page_number` keeps
/// the single-parent KiCad shape with its computed parent path.
fn write_sheet_instance_pages(
    output: &mut String,
    sheet: &Sheet,
    data: &core::project::SchematicData,
) {
    let entries: Vec<SheetInstancePage> = if !sheet.instance_pages.is_empty() {
        sheet.instance_pages.clone()
    } else if let Some(page) = sheet.page_number {
        let path = data.sheet_parent_instance_path(sheet.id).unwrap_or_else(|| "/".to_string());
        vec![SheetInstancePage { project: String::new(), path, page, preserved: Vec::new() }]
    } else {
        Vec::new()
    };
    if entries.is_empty() {
        return;
    }
    let mut projects: Vec<(&str, Vec<&SheetInstancePage>)> = Vec::new();
    for entry in &entries {
        match projects.iter_mut().find(|(project, _)| *project == entry.project) {
            Some((_, list)) => list.push(entry),
            None => projects.push((entry.project.as_str(), vec![entry])),
        }
    }
    if projects.len() == 1 && projects[0].1.len() == 1 {
        let (project, list) = &projects[0];
        let entry = list[0];
        let mut line = format!(
            "    (instances (project {} (path {} (page {})",
            quote(project),
            quote(&entry.path),
            quote(&entry.page.to_string())
        );
        for node in &entry.preserved {
            let _ = write!(line, " {}", node.source);
        }
        line.push_str("))) ");
        line.pop();
        let _ = writeln!(output, "{line}");
        return;
    }
    let _ = writeln!(output, "    (instances");
    for (project, list) in projects {
        let _ = writeln!(output, "      (project {}", quote(project));
        for entry in list {
            let mut line = format!(
                "        (path {} (page {})",
                quote(&entry.path),
                quote(&entry.page.to_string())
            );
            for node in &entry.preserved {
                let _ = write!(line, " {}", node.source);
            }
            line.push(')');
            let _ = writeln!(output, "{line}");
        }
        let _ = writeln!(output, "      )");
    }
    let _ = writeln!(output, "    )");
}

fn write_sheet(output: &mut String, sheet: &Sheet, data: &core::project::SchematicData) {
    let _ = writeln!(
        output,
        "  (sheet (at {} {}) (size {} {})",
        number(sheet.position.x),
        number(sheet.position.y),
        number(sheet.size.x),
        number(sheet.size.y)
    );
    for node in &sheet.preserved {
        if matches!(node.head.as_str(), "at" | "size" | "uuid" | "property" | "pin") {
            continue;
        }
        write_node(output, &node.source, 4);
    }
    let mut wrote_name = false;
    let mut wrote_file = false;
    for node in &sheet.preserved {
        if node.head != "property" {
            continue;
        }
        let mut expression = match parse_document(&node.source) {
            Ok(expression) => expression,
            Err(_) => {
                write_node(output, &node.source, 4);
                continue;
            }
        };
        let name = expression
            .items()
            .and_then(|items| items.get(1))
            .and_then(SExpr::atom)
            .map(str::to_string);
        match name.as_deref() {
            Some("Sheetname") => {
                set_property_value(&mut expression, &sheet.name);
                wrote_name = true;
            }
            Some("Sheetfile") => {
                set_property_value(&mut expression, &sheet.file_name);
                wrote_file = true;
            }
            _ => {}
        }
        write_node(output, &expression.to_source(), 4);
    }
    if !wrote_name {
        let _ = writeln!(
            output,
            "    (property \"Sheetname\" {} (at {} {} 0) (effects (font (size 1.27 1.27)) (justify left bottom)))",
            quote(&sheet.name),
            number(sheet.position.x),
            number(sheet.position.y - 0.762)
        );
    }
    if !wrote_file {
        let _ = writeln!(
            output,
            "    (property \"Sheetfile\" {} (at {} {} 0) (effects (font (size 1.27 1.27)) (justify left top)))",
            quote(&sheet.file_name),
            number(sheet.position.x),
            number(sheet.position.y + sheet.size.y + 0.762)
        );
    }
    let mut emitted_pins = vec![false; sheet.pins.len()];
    for node in &sheet.preserved {
        if node.head != "pin" {
            continue;
        }
        let mut expression = match parse_document(&node.source) {
            Ok(expression) => expression,
            Err(_) => continue,
        };
        let pin_id = expression
            .child("uuid")
            .and_then(|uuid| uuid.get(1))
            .and_then(SExpr::atom)
            .and_then(|value| Uuid::parse_str(value).ok());
        let Some(index) = sheet
            .pins
            .iter()
            .enumerate()
            .find(|(index, pin)| !emitted_pins[*index] && Some(pin.id) == pin_id)
            .map(|(index, _)| index)
        else {
            continue;
        };
        merge_sheet_pin_source(&mut expression, &sheet.pins[index]);
        emitted_pins[index] = true;
        write_node(output, &expression.to_source(), 4);
    }
    for (index, pin) in sheet.pins.iter().enumerate() {
        if emitted_pins[index] {
            continue;
        }
        let mut justify = String::new();
        if pin.justify_left {
            justify.push_str(" left");
        }
        if pin.justify_right {
            justify.push_str(" right");
        }
        let effects = if justify.is_empty() {
            format!("(effects (font (size {0} {0})))", number(pin.font_size))
        } else {
            format!("(effects (font (size {0} {0})) (justify{1}))", number(pin.font_size), justify)
        };
        let _ = writeln!(
            output,
            "    (pin {} {} (at {} {} {}) {} (uuid {}))",
            quote(&pin.name),
            pin_type_keyword(pin.electrical_type),
            number(pin.position.x),
            number(pin.position.y),
            number(pin.rotation),
            effects,
            quote(&pin.id.to_string())
        );
    }
    write_sheet_instance_pages(output, sheet, data);
    let _ = writeln!(output, "    (uuid {})", quote(&sheet.id.to_string()));
    output.push_str("  )\n");
}

fn set_property_value(expression: &mut SExpr, value: &str) {
    if let SExpr::List(items) = expression {
        while items.len() < 3 {
            items.push(SExpr::Quoted(String::new()));
        }
        items[2] = SExpr::Quoted(value.to_string());
    }
}

fn merge_sheet_pin_source(expression: &mut SExpr, pin: &SheetPin) {
    let SExpr::List(items) = expression else {
        return;
    };
    while items.len() < 3 {
        items.push(SExpr::Quoted(String::new()));
    }
    items[1] = SExpr::Quoted(pin.name.clone());
    items[2] = SExpr::Atom(pin_type_keyword(pin.electrical_type).to_string());
    match items.iter_mut().find(|item| item.head() == Some("at")) {
        Some(SExpr::List(at_items)) => {
            while at_items.len() < 4 {
                at_items.push(SExpr::Atom("0".to_string()));
            }
            at_items[1] = SExpr::Atom(number(pin.position.x));
            at_items[2] = SExpr::Atom(number(pin.position.y));
            at_items[3] = SExpr::Atom(number(pin.rotation));
        }
        _ => items.push(SExpr::List(vec![
            SExpr::Atom("at".to_string()),
            SExpr::Atom(number(pin.position.x)),
            SExpr::Atom(number(pin.position.y)),
            SExpr::Atom(number(pin.rotation)),
        ])),
    }
    let effects_index = match items.iter().position(|item| item.head() == Some("effects")) {
        Some(index) => index,
        None => {
            items.push(SExpr::List(vec![SExpr::Atom("effects".to_string())]));
            items.len() - 1
        }
    };
    if let SExpr::List(effects) = &mut items[effects_index] {
        set_effects_font_size(effects, pin.font_size);
        let mut justify = Vec::new();
        if pin.justify_left {
            justify.push("left");
        }
        if pin.justify_right {
            justify.push("right");
        }
        let existing_vertical: Vec<String> = effects
            .iter()
            .flat_map(|item| item.items().into_iter().flatten().skip(1))
            .filter_map(SExpr::atom)
            .filter(|token| matches!(*token, "top" | "bottom"))
            .map(str::to_string)
            .collect();
        let mut tokens: Vec<&str> = justify;
        tokens.extend(existing_vertical.iter().map(String::as_str));
        set_effects_justify(effects, &tokens);
    }
}

fn write_sheet_instances(output: &mut String, data: &core::project::SchematicData) {
    let root_page = data
        .sheets
        .iter()
        .find(|sheet| sheet.parent.is_none())
        .and_then(|sheet| sheet.page_number)
        .unwrap_or(1);
    let _ = writeln!(
        output,
        "  (sheet_instances\n    (path \"/\" (page {}))",
        quote(&root_page.to_string())
    );
    for (page, sheet) in (2..).zip(data.sheets.iter().filter(|sheet| sheet.parent.is_some())) {
        let page = sheet.page_number.unwrap_or(page);
        let _ = writeln!(
            output,
            "    (path {} (page {}))",
            quote(&format!("/{}", sheet.id)),
            quote(&page.to_string())
        );
    }
    output.push_str("  )\n");
}

fn preserved_children(node: &SExpr, excluded: &[&str]) -> Vec<PreservedNode> {
    node.items()
        .unwrap_or_default()
        .iter()
        .skip(1)
        .filter(|child| !child.head().is_some_and(|head| excluded.contains(&head)))
        .filter_map(preserved_node)
        .collect()
}

fn preserved_node(node: &SExpr) -> Option<PreservedNode> {
    Some(PreservedNode { head: node.head()?.to_string(), source: node.to_source() })
}

fn has_head(nodes: &[PreservedNode], head: &str) -> bool {
    nodes.iter().any(|node| node.head == head)
}

fn write_preserved(output: &mut String, nodes: &[PreservedNode], head: &str, indent: usize) {
    for node in nodes.iter().filter(|node| node.head == head) {
        write_node(output, &node.source, indent);
    }
}

fn write_node(output: &mut String, source: &str, indent: usize) {
    for _ in 0..indent {
        output.push(' ');
    }
    output.push_str(source);
    output.push('\n');
}

#[derive(Default)]
struct Warnings {
    preserved: BTreeSet<String>,
    notes: BTreeSet<String>,
}

impl Warnings {
    fn preserved(&mut self, head: &str) {
        self.preserved.insert(head.to_string());
    }

    fn note(&mut self, message: impl Into<String>) {
        self.notes.insert(message.into());
    }

    fn finish(self) -> Vec<String> {
        let mut messages: Vec<String> = self
            .preserved
            .into_iter()
            .map(|head| format!("preserved unsupported '{head}' construct(s) for export"))
            .collect();
        messages.extend(self.notes);
        messages
    }
}

fn child_atom(node: &SExpr, child: &str) -> Option<String> {
    node.child(child)?.get(1)?.atom().map(str::to_string)
}

fn parse_at(node: &SExpr) -> Result<(Point, f64), ParseError> {
    let at = node
        .child("at")
        .ok_or_else(|| ParseError::Syntax("object is missing its position".to_string()))?;
    let x = number_at(at, 1, "x")?;
    let y = number_at(at, 2, "y")?;
    let rotation = match at.get(3).and_then(SExpr::atom) {
        Some(value) => value
            .parse::<f64>()
            .map_err(|_| ParseError::Syntax(format!("invalid rotation '{value}'")))?,
        None => 0.0,
    };
    Ok((Point::new(x, y), rotation))
}

fn number_at(items: &[SExpr], index: usize, field: &str) -> Result<f64, ParseError> {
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

fn parse_uuid(node: &SExpr) -> Option<Uuid> {
    node.child("uuid")
        .and_then(|uuid| uuid.get(1))
        .and_then(SExpr::atom)
        .and_then(|value| Uuid::parse_str(value).ok())
}

fn quote(value: &str) -> String {
    let mut quoted = String::new();
    write_quoted(&mut quoted, value);
    quoted
}

#[cfg(test)]
mod title_block_tests {
    use super::{
        paper_size_mm, parse_schematic, read_title_block, write_schematic, write_title_block,
    };

    #[test]
    fn title_block_and_paper_size_round_trip_and_update() {
        let input = r#"(kicad_sch (version 20231120) (generator eeschema)
  (uuid "00000000-0000-0000-0000-000000000001")
  (paper "A3")
  (title_block (title "Old") (date "2025-01-01") (rev "A") (company "KaiCad") (comment 1 "Note, one"))
  (lib_symbols)
)"#;
        let parsed = parse_schematic(input).expect("parse title block");
        let block = read_title_block(parsed.data.source.as_ref());
        assert_eq!(block.paper, "A3");
        assert!(!block.portrait);
        assert_eq!(block.title, "Old");
        assert_eq!(block.date, "2025-01-01");
        assert_eq!(block.revision, "A");
        assert_eq!(block.company, "KaiCad");
        assert_eq!(block.comments, vec!["Note, one".to_string()]);

        let mut data = parsed.data;
        let mut updated = block.clone();
        updated.paper = "USLetter".to_string();
        updated.portrait = true;
        updated.title = "New \"quoted\"".to_string();
        updated.revision = "B".to_string();
        write_title_block(&mut data.source, &updated).expect("write title block");
        let text = write_schematic(&data).expect("write schematic");
        assert!(text.contains("(paper \"USLetter\" portrait)"), "{text}");
        assert!(text.contains("(title \"New \\\"quoted\\\"\")"), "{text}");
        assert!(text.contains("(comment 1 \"Note, one\")"), "{text}");
        let reparsed = parse_schematic(&text).expect("reparse title block");
        assert_eq!(read_title_block(reparsed.data.source.as_ref()), updated);

        let mut unsupported = updated.clone();
        unsupported.paper = "NoSuchPaper".to_string();
        let before = data.source.clone();
        assert!(write_title_block(&mut data.source, &unsupported).is_err());
        assert_eq!(data.source, before);

        assert_eq!(paper_size_mm("A4", false), Some((297.0, 210.0)));
        assert_eq!(paper_size_mm("A4", true), Some((210.0, 297.0)));
        assert_eq!(paper_size_mm("USLetter", false), Some((279.4, 215.9)));
        assert_eq!(paper_size_mm("NoSuchPaper", false), None);
    }
}

fn number(value: f64) -> String {
    let mut text = format!("{value:.6}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text == "-0" {
        text = "0".to_string();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::{load_schematic, parse_schematic, save_schematic, wildcard_match, write_schematic};
    use crate::{NetClassPattern, ProjectFile};
    use std::collections::BTreeMap;

    const FIXTURE: &str = r#"(kicad_sch (version 20231120) (generator eeschema)
  (uuid "00000000-0000-0000-0000-000000000001")
  (paper "A4")
  (lib_symbols (symbol "Device:R" (property "Reference" "R")))
  (junction (at 10 10) (diameter 0) (color 0 0 0 0) (uuid "00000000-0000-0000-0000-000000000002"))
  (no_connect (at 20 10) (uuid "00000000-0000-0000-0000-000000000003"))
  (wire (pts (xy 10 10) (xy 20 10)) (stroke (width 0) (type default)) (uuid "00000000-0000-0000-0000-000000000004"))
  (label "SDA" (at 10 10 0) (effects (font (size 1.27 1.27))) (uuid "00000000-0000-0000-0000-000000000005"))
  (global_label "GND" (shape input) (at 20 10 180) (uuid "00000000-0000-0000-0000-000000000006"))
  (symbol (lib_id "Device:R") (at 30 20 90) (unit 1)
    (property "Reference" "R1" (at 30 20 0) (effects (font (size 1.27 1.27))))
    (property "Value" "10k" (at 30 20 0))
    (pin "1" (uuid "00000000-0000-0000-0000-000000000007"))
    (instances (project "test" (path "/00000000-0000-0000-0000-000000000001" (reference "R1") (unit 1))))
    (uuid "00000000-0000-0000-0000-000000000008"))
  (sheet (at 100 100) (size 20 10)
    (property "Sheetname" "Power" (at 100 100 0))
    (property "Sheetfile" "power.kicad_sch" (at 100 100 0))
    (pin "EN" input (at 120 102.54 0)
      (effects (font (size 1.27 1.27)) (justify right))
      (uuid "00000000-0000-0000-0000-00000000000b"))
    (uuid "00000000-0000-0000-0000-000000000009"))
  (sheet_instances (path "/" (page "1")))
  (text "note" (at 0 0 0) (uuid "00000000-0000-0000-0000-00000000000a"))
)"#;

    #[test]
    fn imports_components_wires_labels_junctions_and_sheets() {
        let imported = parse_schematic(FIXTURE).expect("fixture parses");
        let data = &imported.data;

        assert_eq!(data.sheets.len(), 2);
        assert_eq!(data.sheets[0].components.len(), 1);
        assert_eq!(data.sheets[0].children.len(), 1);
        assert_eq!(data.sheets[0].wires.len(), 1);
        assert_eq!(data.sheets[0].junctions.len(), 1);
        assert_eq!(data.sheets[0].no_connects.len(), 1);
        assert_eq!(data.sheets[0].labels.len(), 2);
        assert_eq!(data.components.len(), 1);

        let component = &data.components[0];
        assert_eq!(component.reference_designator, "R1");
        assert_eq!(component.library_id, "Device:R");
        assert_eq!(component.placement.position.x, 30.0);
        assert_eq!(component.placement.rotation, 90.0);
        assert_eq!(component.placement.unit, 1);
        assert_eq!(data.sheets[1].name, "Power");
        assert_eq!(data.sheets[1].file_name, "power.kicad_sch");
        let pin = &data.sheets[1].pins[0];
        assert_eq!(data.sheets[1].pins.len(), 1);
        assert_eq!(pin.name, "EN");
        assert!(matches!(pin.electrical_type, core::symbol::PinType::Input));
        assert_eq!(pin.position, core::Point::new(120.0, 102.54));
        assert_eq!(pin.rotation, 0.0);
        assert_eq!(pin.font_size, 1.27);
        assert!(pin.justify_right);
        assert!(!pin.justify_left);
        assert_eq!(
            pin.id,
            uuid::Uuid::parse_str("00000000-0000-0000-0000-00000000000b").expect("pin uuid")
        );
        assert_eq!(data.sheets[0].graphics.len(), 1);
        assert!(matches!(
            &data.sheets[0].graphics[0],
            core::sheet::SheetGraphic::Text { text, .. } if text == "note"
        ));
    }

    #[test]
    fn buses_entries_and_sheet_graphics_round_trip() {
        let fixture = r#"(kicad_sch (version 20231120) (generator eeschema)
  (uuid "00000000-0000-0000-0000-000000000101")
  (lib_symbols)
  (bus (pts (xy 10 10) (xy 40 10) (xy 40 30)) (stroke (width 0) (type default) (color 0 0 0 5)) (uuid "00000000-0000-0000-0000-000000000102"))
  (bus_entry (at 15 10) (size 2.54 -2.54) (stroke (width 0) (type default)) (uuid "00000000-0000-0000-0000-000000000103"))
  (polyline (pts (xy 1 1) (xy 3 2) (xy 5 1)) (stroke (width 0.3) (type default) (color 255 0 0 1)) (fill (type none)) (uuid "00000000-0000-0000-0000-000000000104"))
  (rectangle (start 60 20) (end 70 30) (stroke (width 0.2) (type dash)) (fill (type background)) (uuid "00000000-0000-0000-0000-000000000105"))
  (circle (center 80 20) (radius 4) (stroke (width 0)) (fill (type outline)) (uuid "00000000-0000-0000-0000-000000000106"))
  (arc (start 90 10) (mid 94 14) (end 90 18) (stroke (width 0)) (fill (type none)) (uuid "00000000-0000-0000-0000-000000000107"))
  (text "Hello bus" (exclude_from_sim no) (at 12 30 90) (effects (font (size 2 2)) (justify left)) (uuid "00000000-0000-0000-0000-000000000108"))
  (text_box "opaque" (at 0 0 0) (size 10 10) (uuid "00000000-0000-0000-0000-000000000109"))
)"#;
        let imported = parse_schematic(fixture).expect("fixture parses");
        let sheet = &imported.data.sheets[0];
        assert_eq!(sheet.buses.len(), 1);
        assert_eq!(sheet.buses[0].points.len(), 3);
        assert_eq!(sheet.bus_entries.len(), 1);
        assert_eq!(sheet.bus_entries[0].end(), core::Point::new(17.54, 7.46));
        assert_eq!(sheet.graphics.len(), 6);
        assert!(matches!(
            &sheet.graphics[5],
            core::sheet::SheetGraphic::TextBox { text, size, rotation, .. }
                if text == "opaque" && size.x == 10.0 && size.y == 10.0 && *rotation == 0.0
        ));

        let exported = write_schematic(&imported.data).expect("export");
        assert!(exported.contains(" (bus (pts"));
        assert!(exported.contains(" (bus_entry (at 15 10) (size 2.54 -2.54)"));
        assert!(exported.contains("(polyline (pts (xy 1 1) (xy 3 2) (xy 5 1))"));
        assert!(exported.contains("color 255 0 0 1"));
        assert!(exported.contains("(rectangle (start 60 20) (end 70 30)"));
        assert!(exported.contains("(circle (center 80 20) (radius 4)"));
        assert!(exported.contains("(arc (start 90 10) (mid 94 14) (end 90 18)"));
        assert!(exported.contains("(text \"Hello bus\" (at 12 30 90)"));
        assert!(exported.contains("(justify left)"));
        assert!(exported.contains("(text_box \"opaque\""));
        let reopened = parse_schematic(&exported).expect("reopen");
        let reopened_sheet = &reopened.data.sheets[0];
        assert_eq!(reopened_sheet.buses.len(), 1);
        assert_eq!(reopened_sheet.buses[0].id, sheet.buses[0].id);
        assert_eq!(reopened_sheet.bus_entries[0].size, sheet.bus_entries[0].size);
        assert_eq!(reopened_sheet.graphics.len(), 6);
        assert_eq!(reopened_sheet.graphics[4].id(), sheet.graphics[4].id());
        assert_eq!(reopened_sheet.graphics[5].id(), sheet.graphics[5].id());
    }

    #[test]
    fn bus_alias_round_trip_preserves_members_and_unknown_children() {
        let fixture = r#"(kicad_sch (version 20231120) (generator eeschema)
  (uuid "00000000-0000-0000-0000-000000000201")
  (lib_symbols)
  (bus_alias "USB" (members "DP" "DM" "VBUS") (color 1 2 3) (uuid "00000000-0000-0000-0000-000000000202"))
)"#;
        let imported = parse_schematic(fixture).expect("fixture parses");
        let aliases = &imported.data.sheets[0].bus_aliases;
        assert_eq!(aliases.len(), 1);
        assert_eq!(aliases[0].name, "USB");
        assert_eq!(aliases[0].members, vec!["DP", "DM", "VBUS"]);
        assert_eq!(aliases[0].preserved.len(), 2);

        let exported = write_schematic(&imported.data).expect("export");
        assert!(
            exported.contains("(bus_alias \"USB\" (members \"DP\" \"DM\" \"VBUS\") (color 1 2 3)")
        );
        let reopened = parse_schematic(&exported).expect("reopen");
        let reopened_alias = &reopened.data.sheets[0].bus_aliases[0];
        assert_eq!(reopened_alias.name, "USB");
        assert_eq!(reopened_alias.members, aliases[0].members);
        assert_eq!(reopened_alias.preserved.len(), 2);
    }

    #[test]
    fn bus_alias_requires_members() {
        let fixture = r#"(kicad_sch (version 20231120) (generator eeschema)
  (uuid "00000000-0000-0000-0000-000000000203")
  (lib_symbols)
  (bus_alias "USB")
)"#;
        assert!(parse_schematic(fixture).is_err());
    }

    #[test]
    fn component_property_text_effects_parse_and_default() {
        let fixture = r#"(kicad_sch (version 20231120) (generator eeschema)
  (uuid "00000000-0000-0000-0000-000000000001")
  (paper "A4")
  (lib_symbols (symbol "Device:R" (property "Reference" "R")))
  (symbol (lib_id "Device:R") (at 30 20 90) (unit 1)
    (property "Reference" "R1" (at 32 18 90)
      (effects (font (size 2.5 2.5)) (justify right top bottom)))
    (property "Value" "10k" (at 32 22 0))
    (pin "1" (uuid "00000000-0000-0000-0000-000000000002"))
    (uuid "00000000-0000-0000-0000-000000000003"))
  (sheet_instances (path "/" (page "1")))
)"#;
        let imported = parse_schematic(fixture).expect("fixture parses");
        let placements = &imported.data.components[0].property_placements;
        let reference = placements
            .iter()
            .find(|placement| placement.name == "Reference")
            .expect("Reference placement");
        assert_eq!(reference.position, core::Point::new(32.0, 18.0));
        assert_eq!(reference.rotation, 90.0);
        assert_eq!(reference.font_size, 2.5);
        assert!(!reference.justify_left);
        assert!(reference.justify_right);
        assert!(reference.justify_top);
        assert!(reference.justify_bottom);

        let value =
            placements.iter().find(|placement| placement.name == "Value").expect("Value placement");
        assert_eq!(value.position, core::Point::new(32.0, 22.0));
        assert_eq!(value.rotation, 0.0);
        assert_eq!(value.font_size, core::component::DEFAULT_PROPERTY_FONT_SIZE);
        assert!(!value.justify_left);
        assert!(!value.justify_right);
        assert!(!value.justify_top);
        assert!(!value.justify_bottom);
    }

    #[test]
    fn export_preserves_library_and_unknown_nodes_and_reimports() {
        let imported = parse_schematic(FIXTURE).expect("fixture parses");
        let document = write_schematic(&imported.data).expect("schematic writes");

        assert!(document.contains("(lib_symbols (symbol \"Device:R\""));
        assert!(document.contains("(text \"note\""));
        assert!(document.contains("(global_label \"GND\""));
        assert!(document.contains("(sheet_instances (path \"/\" (page \"1\")))"));

        let restored = parse_schematic(&document).expect("written schematic parses");
        assert_eq!(restored.data.components.len(), 1);
        assert_eq!(restored.data.sheets.len(), 2);
        assert_eq!(restored.data.sheets[1].pins.len(), 1);
        assert_eq!(restored.data.sheets[1].pins[0].name, "EN");
        assert_eq!(
            restored.data.components[0]
                .properties
                .iter()
                .find(|property| property.name == "Value")
                .map(|property| property.value.as_str()),
            Some("10k")
        );
    }

    #[test]
    fn mirrored_rotated_and_restyled_component_fields_round_trip() {
        let imported = parse_schematic(FIXTURE).expect("fixture parses");
        let mut data = imported.data;
        let component = &mut data.components[0];
        component.placement.rotation = 90.0;
        component.placement.mirror = Some(core::component::ComponentMirror::Y);
        component.placement.body_style = 2;
        component.property_placements[0].position = core::Point::new(31.0, 21.0);
        component.property_placements[0].rotation = 180.0;
        component.reference_designator = "R9".to_string();
        component
            .properties
            .iter_mut()
            .find(|property| property.name == "Reference")
            .expect("Reference property")
            .value = "R9".to_string();

        let document = write_schematic(&data).expect("schematic writes");
        assert!(document.contains("(mirror y)"), "{document}");
        assert!(document.contains("(convert 2)"), "{document}");
        assert!(document.contains("(at 31 21 180)"), "{document}");
        assert!(document.contains("(reference \"R9\")"), "{document}");
        assert!(!document.contains("(reference \"R1\")"), "{document}");

        let restored = parse_schematic(&document).expect("written schematic parses").data;
        let restored_component = &restored.components[0];
        assert_eq!(restored_component.reference_designator, "R9");
        assert_eq!(restored_component.placement.rotation, 90.0);
        assert_eq!(restored_component.placement.mirror, Some(core::component::ComponentMirror::Y));
        assert_eq!(restored_component.placement.body_style, 2);
        assert_eq!(
            restored_component.property_placements[0].position,
            core::Point::new(31.0, 21.0)
        );
        assert_eq!(restored_component.property_placements[0].rotation, 180.0);

        let mut cleared = restored;
        cleared.components[0].placement.mirror = None;
        let document = write_schematic(&cleared).expect("cleared schematic writes");
        assert!(!document.contains("(mirror "), "old mirror source is not re-emitted");
    }

    #[test]
    fn legacy_symbol_instance_reference_tracks_component_edit() {
        let legacy = r#"(kicad_sch (version 20211123) (generator eeschema)
  (uuid "00000000-0000-0000-0000-000000000001")
  (lib_symbols (symbol "Device:R" (property "Reference" "R")))
  (symbol (lib_id "Device:R") (at 10 10 0) (unit 1)
    (property "Reference" "R1" (at 10 10 0) (effects (font (size 1.27 1.27))))
    (uuid "00000000-0000-0000-0000-000000000008"))
  (symbol_instances
    (path "/00000000-0000-0000-0000-000000000001/00000000-0000-0000-0000-000000000008"
      (reference "R1") (unit 1))))"#;
        let mut data = parse_schematic(legacy).expect("legacy fixture parses").data;
        data.components[0].reference_designator = "R5".to_string();
        data.components[0]
            .properties
            .iter_mut()
            .find(|property| property.name == "Reference")
            .expect("Reference property")
            .value = "R5".to_string();

        let document = write_schematic(&data).expect("legacy schematic writes");
        assert!(document.contains("(symbol_instances"), "{document}");
        assert!(document.contains("(reference \"R5\")"), "{document}");
        assert!(!document.contains("(reference \"R1\")"), "{document}");
        let restored = parse_schematic(&document).expect("rewritten schematic parses").data;
        assert_eq!(restored.components[0].reference_designator, "R5");
    }

    #[test]
    fn directive_labels_rule_areas_and_legacy_flags_round_trip() {
        let fixture = r#"(kicad_sch (version 20231120) (generator eeschema)
  (uuid "00000000-0000-0000-0000-000000000001")
  (lib_symbols)
  (netclass_flag "" (length 2.54) (shape round) (at 10 10 0)
    (effects (font (size 1.27 1.27)) (justify left bottom))
    (uuid "00000000-0000-0000-0000-000000000010")
    (property "Net Class" "HV" (at 10 10 0) (effects (font (size 1.27 1.27))) (justify left)))
  (directive_label "" (length 3.0) (shape rectangle) (at 20 30 90)
    (fields_autoplaced yes)
    (effects (font (size 1.5 1.5)) (justify left bottom))
    (uuid "00000000-0000-0000-0000-000000000011")
    (property "Net Class" "LV" (at 20 30 90) (effects (font (size 1.27 1.27))) (justify left))
    (property "Component Class" "POWER" (at 20 30 90) (effects (font (size 1.27 1.27))) (justify left))
    (property "Custom" "keep" (at 20 30 90) (effects (font (size 1.27 1.27))) (justify left)))
  (rule_area (exclude_from_sim yes) (in_bom no) (on_board yes) (dnp yes)
    (polyline (pts (xy 0 0) (xy 10 0) (xy 10 10))
      (stroke (width 0.3) (type dash)) (fill (type none))
      (uuid "00000000-0000-0000-0000-000000000012")))
  (rule_area (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no)
    (rectangle (start 20 20) (end 30 30)
      (stroke (width 0.15) (type dash)) (fill (type none))
      (uuid "00000000-0000-0000-0000-000000000013")))
  (sheet_instances (path "/" (page "1")))
)"#;
        let imported = parse_schematic(fixture).expect("directive fixture parses");
        let sheet = &imported.data.sheets[0];
        assert_eq!(sheet.directive_labels.len(), 2);
        let legacy = &sheet.directive_labels[0];
        assert_eq!(legacy.net_class(), "HV");
        assert_eq!(legacy.component_class(), "");
        assert_eq!(legacy.position, core::Point::new(10.0, 10.0));
        let directive = &sheet.directive_labels[1];
        assert_eq!(directive.length, 3.0);
        assert_eq!(directive.shape, "rectangle");
        assert_eq!(directive.rotation, 90.0);
        assert_eq!(directive.font_size, 1.5);
        assert_eq!(directive.net_class(), "LV");
        assert_eq!(directive.component_class(), "POWER");
        assert!(
            directive.fields.iter().any(|field| field.name == "Custom" && field.value == "keep")
        );
        assert!(directive.preserved.iter().any(|node| node.head == "fields_autoplaced"));
        assert_eq!(sheet.rule_areas.len(), 2);
        let area = &sheet.rule_areas[0];
        assert_eq!(area.points.len(), 3);
        assert_eq!(area.width, 0.3);
        assert_eq!(area.stroke_type, "dash");
        assert!(area.exclude_from_sim);
        assert!(!area.in_bom);
        assert!(area.on_board);
        assert!(area.dnp);
        let rectangle = &sheet.rule_areas[1];
        assert_eq!(rectangle.points.len(), 4);
        assert_eq!(rectangle.width, 0.15);
        assert!(!rectangle.exclude_from_sim);
        assert!(rectangle.in_bom);
        assert!(!rectangle.dnp);

        let exported = write_schematic(&imported.data).expect("export");
        assert!(exported.contains("(directive_label"), "{exported}");
        assert!(exported.contains("(fields_autoplaced yes)"), "{exported}");
        assert!(exported.contains("(property \"Component Class\" \"POWER\""), "{exported}");
        assert!(
            exported
                .contains("(rule_area (exclude_from_sim yes) (in_bom no) (on_board yes) (dnp yes)"),
            "{exported}"
        );
        let reopened = parse_schematic(&exported).expect("reopen");
        let reopened_sheet = &reopened.data.sheets[0];
        assert_eq!(reopened_sheet.directive_labels.len(), 2);
        assert_eq!(reopened_sheet.rule_areas.len(), 2);
        assert_eq!(reopened_sheet.directive_labels[1].net_class(), "LV");
        assert_eq!(reopened_sheet.directive_labels[1].component_class(), "POWER");
        assert_eq!(reopened_sheet.rule_areas[0].points, sheet.rule_areas[0].points);
        assert_eq!(reopened_sheet.rule_areas[1].points, sheet.rule_areas[1].points);
        assert!(reopened_sheet.rule_areas[0].exclude_from_sim);
        assert!(!reopened_sheet.rule_areas[0].in_bom);
        assert!(reopened_sheet.rule_areas[0].dnp);

        let mut edited = reopened.data;
        let label = &mut edited.sheets[0].directive_labels[1];
        label.set_net_class("SAFE");
        label.set_component_class("");
        let exported = write_schematic(&edited).expect("export edited");
        assert!(!exported.contains("\"Component Class\" \"POWER\""), "{exported}");
        let reopened = parse_schematic(&exported).expect("reopen edited");
        assert_eq!(reopened.data.sheets[0].directive_labels[1].net_class(), "SAFE");
        assert_eq!(reopened.data.sheets[0].directive_labels[1].component_class(), "");
    }

    #[test]
    fn project_netclass_patterns_and_assignments_round_trip() {
        let mut project = ProjectFile::parse(
            r#"{"net_settings":{"classes":[{"name":"Power"}],
               "netclass_patterns":[{"pattern":" +3V3* ","netclass":" Power "},
                 {"pattern":"","netclass":"Power"},{"pattern":"GND?","netclass":"Power"},
                 {"pattern":" +3V3* ","netclass":"Power"}],
               "netclass_assignments":{"VIN":[" Power ","HV","HV"],"GND":[],"OLD":"Power"},
               "meta":{"version":1}}}"#,
        )
        .expect("project parses");
        let patterns = project.netclass_patterns();
        assert_eq!(
            patterns,
            vec![
                NetClassPattern { pattern: "+3V3*".into(), net_class: "Power".into() },
                NetClassPattern { pattern: "GND?".into(), net_class: "Power".into() },
            ]
        );
        let assignments = project.netclass_assignments();
        assert_eq!(assignments["OLD"], vec!["Power".to_string()]);
        assert_eq!(assignments["VIN"], vec!["HV".to_string(), "Power".to_string()]);
        assert!(!assignments.contains_key("GND"));
        assert!(wildcard_match("+3V3*", "+3V3_A"));
        assert!(wildcard_match("GND?", "GND1"));
        assert!(!wildcard_match("GND?", "GND12"));

        project.set_netclass_patterns(&[
            NetClassPattern { pattern: " USB* ".into(), net_class: " Fast ".into() },
            NetClassPattern { pattern: "".into(), net_class: "Fast".into() },
        ]);
        project.set_netclass_assignments(&BTreeMap::from([
            ("SIG".to_string(), vec!["Fast".to_string(), "Fast".to_string()]),
            ("NONE".to_string(), Vec::new()),
        ]));
        assert_eq!(project.value["net_settings"]["meta"]["version"], 1);
        assert_eq!(project.value["net_settings"]["classes"][0]["name"], "Power");
        assert_eq!(
            project.value["net_settings"]["netclass_patterns"],
            serde_json::json!([{"pattern":"USB*","netclass":"Fast"}])
        );
        assert_eq!(
            project.value["net_settings"]["netclass_assignments"],
            serde_json::json!({"SIG":["Fast"]})
        );
        assert_eq!(project.netclass_patterns().len(), 1);
        assert_eq!(project.netclass_assignments()["SIG"], vec!["Fast".to_string()]);
    }

    #[test]
    fn project_file_lists_sorted_unique_netclass_names() {
        let project = ProjectFile::parse(
            r#"{"net_settings":{"classes":[{"name":"Default"},{"name":" HV "},{"name":"HV"},{"name":""},{"track_width":1}]}}"#,
        )
        .expect("project parses");
        assert_eq!(project.netclass_names(), vec!["Default".to_string(), "HV".to_string()]);
        let empty = ProjectFile::parse(r#"{"board":{}}"#).expect("empty project parses");
        assert!(empty.netclass_names().is_empty());
    }

    #[test]
    fn project_net_class_limits_skip_default_and_empty_classes() {
        let project = ProjectFile::parse(
            r#"{"net_settings":{"classes":[{"name":"Default","clearance":0.1},
               {"name":"Power","clearance":0.4,"track_width":0.5,"via_drill":0.3},
               {"name":"Empty","clearance":0.0}]}}"#,
        )
        .expect("project parses");
        let limits = project.net_class_limits();
        assert_eq!(limits.len(), 1);
        assert_eq!(limits[0].name, "Power");
        assert_eq!(limits[0].clearance, Some(0.4));
        assert_eq!(limits[0].track_width, Some(0.5));
        assert_eq!(limits[0].via_drill, Some(0.3));
        assert!(limits[0].members.is_empty());
    }

    #[test]
    fn project_clearance_uses_default_netclass_and_netclass_assignments() {
        let project = ProjectFile::parse(
            r#"{
              "board": {"design_settings": {"rules": {"min_clearance": 0.0, "min_copper_edge_clearance": 0.5}}},
              "net_settings": {
                "classes": [
                  {"name":"Default","clearance":0.1,"track_width":0.2},
                  {"name":"Power","clearance":0.4,"track_width":0.5}
                ],
                "netclass_assignments": {"VIN": ["Power"], "GND": []},
                "netclass_patterns": [{"pattern":"+3V3*","netclass":"Power"}]
              }
            }"#,
        )
        .expect("project parses");
        let rules = project.drc_rules();
        assert!((rules.clearance - 0.1).abs() < 1e-12, "clearance was {}", rules.clearance);
        assert_eq!(rules.min_copper_edge_clearance, Some(0.5));

        let mut board = pcb::PcbDesign {
            nets: vec![
                pcb::PcbNet { id: uuid::Uuid::from_u128(1), name: "VIN".into() },
                pcb::PcbNet { id: uuid::Uuid::from_u128(2), name: "GND".into() },
                pcb::PcbNet { id: uuid::Uuid::from_u128(3), name: "+3V3_A".into() },
            ],
            ..pcb::PcbDesign::default()
        };
        let classes = project.net_classes_for(&board);
        board.net_classes = classes;
        let power =
            board.net_classes.iter().find(|class| class.name == "Power").expect("Power class");
        assert_eq!(power.members, vec!["+3V3_A".to_string(), "VIN".to_string()]);
        assert_eq!(power.clearance, Some(0.4));
        assert!(board.net_classes.iter().all(|class| class.name != "Default"));
        assert_eq!(
            board.effective_clearance(&rules, Some(uuid::Uuid::from_u128(1)), None, Some(0)),
            0.4
        );
        assert_eq!(
            board.effective_clearance(&rules, Some(uuid::Uuid::from_u128(2)), None, Some(0)),
            0.1
        );
    }

    #[test]
    fn file_helpers_create_parent_directories() {
        let imported = parse_schematic(FIXTURE).expect("fixture parses");
        let directory =
            std::env::temp_dir().join(format!("kaicad-kicad-sch-test-{}", uuid::Uuid::new_v4()));
        let path = directory.join("nested/main.kicad_sch");
        save_schematic(&imported.data, &path).expect("save schematic");
        let restored = load_schematic(&path).expect("load schematic");
        assert_eq!(restored.data.components.len(), 1);
        std::fs::remove_dir_all(directory).expect("clean temp directory");
    }

    #[test]
    fn wrong_root_is_rejected() {
        assert!(parse_schematic("(kicad_pcb)").is_err());
        assert!(parse_schematic("(kicad_sch (wire (pts)))").is_err());
    }

    #[test]
    fn unwritten_parentheses_are_rejected() {
        assert!(parse_schematic("(kicad_sch (symbol").is_err());
    }

    #[test]
    fn property_font_justify_and_visibility_edits_round_trip() {
        let fixture = r#"(kicad_sch (version 20231120) (generator eeschema)
  (uuid "00000000-0000-0000-0000-000000000001")
  (lib_symbols)
  (symbol (lib_id "Device:R") (at 50.8 54.61 0) (unit 1)
    (property "Reference" "R1" (at 52.832 53.34 0)
      (effects (font (size 1.27 1.27)) (justify left)))
    (property "Value" "10k" (at 52.832 55.88 0) (hide yes)
      (effects (font (size 1.27 1.27))))
    (uuid "00000000-0000-0000-0000-000000000002"))
  (sheet_instances (path "/" (page "1")))
)"#;
        let mut data = parse_schematic(fixture).expect("fixture parses").data;
        let component = &mut data.components[0];
        for placement in &mut component.property_placements {
            if placement.name == "Reference" {
                placement.font_size = 2.5;
                placement.justify_left = false;
                placement.justify_right = true;
                placement.visible = false;
                placement.show_name = true;
                placement.italic = true;
                placement.bold = true;
            }
            if placement.name == "Value" {
                placement.visible = true;
            }
        }

        let document = write_schematic(&data).expect("schematic writes");
        assert!(document.contains("(size 2.5 2.5)"), "{document}");
        assert!(document.contains("(justify right) hide"), "{document}");
        let restored = parse_schematic(&document).expect("written schematic parses").data;
        let placements = &restored.components[0].property_placements;
        let reference = placements.iter().find(|p| p.name == "Reference").expect("Reference");
        assert_eq!(reference.font_size, 2.5);
        assert!(reference.justify_right && !reference.justify_left);
        assert!(!reference.visible);
        assert!(reference.show_name && reference.italic && reference.bold);
        assert!(document.contains("(show_name yes)"), "{document}");
        assert!(document.contains("italic bold"), "{document}");
        let value = placements.iter().find(|p| p.name == "Value").expect("Value");
        assert!(value.visible);
        assert!(
            !document.contains("(property \"Value\" \"10k\" (at 52.832 55.88 0) (hide yes)"),
            "{document}"
        );
    }

    #[test]
    fn sheet_property_placement_effects_and_pin_source_round_trip() {
        let fixture = r#"(kicad_sch (version 20231120) (generator eeschema)
  (uuid "00000000-0000-0000-0000-000000000001")
  (lib_symbols)
  (sheet (at 100 100) (size 20 10)
    (stroke (width 0.1524) (type solid)) (fill (color 0 0 0 0.0000))
    (property "Sheetname" "Sub" (at 100 99.4322 0)
      (effects (font (size 1.27 1.27)) (justify left bottom)))
    (property "Sheetfile" "child.kicad_sch" (at 100 110.5418 0)
      (effects (font (size 1.27 1.27)) (justify left top)))
    (pin "EN" input (at 120 102.54 0)
      (effects (font (size 1.27 1.27)) (justify right bottom))
      (uuid "00000000-0000-0000-0000-00000000000b"))
    (uuid "00000000-0000-0000-0000-000000000009"))
  (sheet_instances (path "/" (page "1")))
)"#;
        let mut data = parse_schematic(fixture).expect("fixture parses").data;
        data.sheets[1].name = "Renamed".to_string();
        data.sheets[1].file_name = "renamed.kicad_sch".to_string();
        data.sheets[1].pins[0].name = "GATE".to_string();
        data.sheets[1].pins[0].font_size = 2.0;
        data.sheets[1].pins[0].justify_left = true;
        data.sheets[1].pins[0].justify_right = false;

        let document = write_schematic(&data).expect("schematic writes");
        assert!(document.contains("(at 100 99.4322 0)"), "{document}");
        assert!(document.contains("(at 100 110.5418 0)"), "{document}");
        assert!(document.contains("(justify left bottom)"), "{document}");
        assert!(document.contains("(justify left top)"), "{document}");
        assert!(document.contains("(property \"Sheetname\" \"Renamed\""), "{document}");
        assert!(document.contains("(property \"Sheetfile\" \"renamed.kicad_sch\""), "{document}");
        assert!(document.contains("(pin \"GATE\" input (at 120 102.54 0) (effects (font (size 2 2)) (justify left bottom))"), "{document}");

        let restored = parse_schematic(&document).expect("written schematic parses").data;
        let sheet = &restored.sheets[1];
        assert_eq!(sheet.name, "Renamed");
        assert_eq!(sheet.file_name, "renamed.kicad_sch");
        assert_eq!(sheet.pins[0].name, "GATE");
        assert_eq!(sheet.pins[0].font_size, 2.0);
        assert!(sheet.pins[0].justify_left);
        assert!(!sheet.pins[0].justify_right);
    }

    #[test]
    fn tables_round_trip_with_cells_spans_and_borders() {
        let fixture = r#"(kicad_sch (version 20260306) (generator eeschema)
  (uuid "00000000-0000-0000-0000-000000000301")
  (lib_symbols)
  (table
    (column_count 2)
    (border (external yes) (header yes) (stroke (width 0.1) (type default)))
    (separators (rows no) (cols yes) (stroke (width 0.1524) (type dash)))
    (column_widths 20.32 30.48)
    (row_heights 5.08 7.62)
    (uuid "00000000-0000-0000-0000-000000000302")
    (cells
      (table_cell "Merged" (at 10 20 0) (size 50.8 5.08) (span 2 1) (effects (font (size 1.5 1.5))) (uuid "00000000-0000-0000-0000-000000000303"))
      (table_cell "" (at 40.64 20 0) (size 20.32 5.08) (span 0 0) (uuid "00000000-0000-0000-0000-000000000304"))
      (table_cell "R1" (at 10 25.08 0) (size 20.32 7.62) (span 1 1) (uuid "00000000-0000-0000-0000-000000000305"))
      (table_cell "10k" (at 30.32 25.08 0) (size 30.48 7.62) (span 1 1) (uuid "00000000-0000-0000-0000-000000000306"))
    )
  )
  (sheet_instances (path "/" (page "1")))
)"#;
        let imported = parse_schematic(fixture).expect("table fixture parses");
        let sheet = &imported.data.sheets[0];
        let core::sheet::SheetGraphic::Table {
            id,
            position,
            column_widths,
            row_heights,
            cells,
            border_external,
            border_header,
            separator_rows,
            separator_cols,
            border_width,
            separator_width,
            ..
        } = &sheet.graphics[0]
        else {
            panic!("expected a table");
        };
        assert_eq!(id.to_string(), "00000000-0000-0000-0000-000000000302");
        assert_eq!(*position, core::Point::new(10.0, 20.0));
        assert_eq!(*column_widths, vec![20.32, 30.48]);
        assert_eq!(*row_heights, vec![5.08, 7.62]);
        assert_eq!(cells.len(), 4);
        assert_eq!(cells[0].text, "Merged");
        assert_eq!(cells[0].col_span, 2);
        assert_eq!(cells[1].row_span, 0);
        assert_eq!(cells[0].font_size, 1.5);
        assert!(*border_external && *border_header);
        assert!(!*separator_rows && *separator_cols);
        assert_eq!(*border_width, 0.1);
        assert_eq!(*separator_width, 0.1524);

        let exported = write_schematic(&imported.data).expect("table writes");
        assert!(exported.contains("(table\n    (column_count 2)"));
        assert!(exported.contains("(separators\n      (rows no)\n      (cols yes)"));
        assert!(exported.contains("(column_widths 20.32 30.48)"));
        assert!(exported.contains("(table_cell \"Merged\""));
        assert!(exported.contains("(span 2 1)"));
        let reopened = parse_schematic(&exported).expect("exported table parses");
        let core::sheet::SheetGraphic::Table { cells: reopened_cells, .. } =
            &reopened.data.sheets[0].graphics[0]
        else {
            panic!("expected a table after reopen");
        };
        assert_eq!(reopened_cells[0].text, "Merged");
        assert_eq!(reopened_cells[3].text, "10k");
        assert_eq!(reopened_cells[0].font_size, 1.5);
    }

    #[test]
    fn symbol_instance_reference_table_round_trips() {
        let fixture = r#"(kicad_sch (version 20260306) (generator eeschema)
  (uuid "00000000-0000-0000-0000-000000000301")
  (lib_symbols (symbol "Device:R" (property "Reference" "R")))
  (symbol (lib_id "Device:R") (at 5 5 0) (unit 1)
    (property "Reference" "R101" (at 5 5 0) (effects (font (size 1.27 1.27))))
    (property "Value" "1k" (at 5 5 0))
    (instances (project "demo"
      (path "/00000000-0000-0000-0000-000000000301/00000000-0000-0000-0000-000000000302" (reference "R101") (unit 1))
      (path "/00000000-0000-0000-0000-000000000301/00000000-0000-0000-0000-000000000303" (reference "R201") (unit 1) (variant "alt"))))
    (uuid "00000000-0000-0000-0000-000000000304"))
)"#;
        let imported = parse_schematic(fixture).expect("instance fixture parses");
        let component = &imported.data.components[0];
        assert_eq!(component.reference_designator, "R101");
        assert_eq!(component.instance_references.len(), 2);
        assert_eq!(
            component.instance_references[0].path,
            "/00000000-0000-0000-0000-000000000301/00000000-0000-0000-0000-000000000302"
        );
        assert_eq!(component.instance_references[0].reference, "R101");
        assert_eq!(component.instance_references[0].project, "demo");
        assert_eq!(component.instance_references[0].unit, Some(1));
        assert_eq!(component.instance_references[1].reference, "R201");
        assert_eq!(component.instance_references[1].preserved.len(), 1);
        let exported = write_schematic(&imported.data).expect("instance fixture writes");
        assert!(exported.contains("(reference \"R201\")"), "{exported}");
        assert!(exported.contains("(variant \"alt\")"), "{exported}");
        let reopened = parse_schematic(&exported).expect("instance export parses");
        assert_eq!(reopened.data.components[0].instance_references, component.instance_references);
    }

    #[test]
    fn sheet_instance_page_table_round_trips() {
        let fixture = r#"(kicad_sch (version 20260306) (generator eeschema)
  (uuid "00000000-0000-0000-0000-000000000601")
  (lib_symbols)
  (sheet (at 100 100) (size 20 10)
    (property "Sheetname" "Sub" (at 100 99 0))
    (property "Sheetfile" "sub.kicad_sch" (at 100 110 0))
    (instances (project "demo" (path "/00000000-0000-0000-0000-000000000601" (page "2"))))
    (uuid "00000000-0000-0000-0000-000000000602"))
  (sheet (at 140 100) (size 20 10)
    (property "Sheetname" "Sub2" (at 140 99 0))
    (property "Sheetfile" "sub.kicad_sch" (at 140 110 0))
    (instances (project "demo"
      (path "/00000000-0000-0000-0000-000000000601/00000000-0000-0000-0000-000000000603" (page "4"))
      (path "/00000000-0000-0000-0000-000000000601/00000000-0000-0000-0000-000000000604" (page "5"))))
    (uuid "00000000-0000-0000-0000-000000000605"))
)"#;
        let imported = parse_schematic(fixture).expect("page table parses");
        let sheet = &imported.data.sheets[2];
        assert_eq!(sheet.page_number, Some(4));
        assert_eq!(sheet.instance_pages.len(), 2);
        assert_eq!(sheet.instance_pages[1].page, 5);
        let exported = write_schematic(&imported.data).expect("page table writes");
        assert!(
            exported.contains(
                "(path \"/00000000-0000-0000-0000-000000000601/00000000-0000-0000-0000-000000000603\" (page \"4\"))"
            ),
            "{exported}"
        );
        assert!(
            exported.contains(
                "(path \"/00000000-0000-0000-0000-000000000601/00000000-0000-0000-0000-000000000604\" (page \"5\"))"
            ),
            "{exported}"
        );
        assert!(
            exported.contains(
                "(instances (project \"demo\" (path \"/00000000-0000-0000-0000-000000000601\" (page \"2\"))))"
            ),
            "{exported}"
        );
        let reopened = parse_schematic(&exported).expect("page table export parses");
        assert_eq!(reopened.data.sheets[2].instance_pages, sheet.instance_pages);
    }

    #[test]
    fn child_sheet_page_number_round_trips() {
        let fixture = r#"(kicad_sch (version 20260306) (generator eeschema)
  (uuid "00000000-0000-0000-0000-000000000401")
  (lib_symbols)
  (sheet (at 100 100) (size 20 10)
    (property "Sheetname" "Sub" (at 100 99 0))
    (property "Sheetfile" "sub.kicad_sch" (at 100 110 0))
    (instances (project "" (path "/00000000-0000-0000-0000-000000000401" (page "5"))))
    (uuid "00000000-0000-0000-0000-000000000402"))
)"#;
        let imported = parse_schematic(fixture).expect("page fixture parses");
        assert_eq!(imported.data.sheets[0].page_number, None);
        assert_eq!(imported.data.sheets[1].page_number, Some(5));
        let exported = write_schematic(&imported.data).expect("page fixture writes");
        assert!(exported.contains("(instances (project \"\" (path \"/00000000-0000-0000-0000-000000000401\" (page \"5\"))))"), "{exported}");
        let reopened = parse_schematic(&exported).expect("page export parses");
        assert_eq!(reopened.data.sheets[1].page_number, Some(5));
    }

    #[test]
    fn sheet_groups_round_trip() {
        let fixture = r#"(kicad_sch (version 20260306) (generator eeschema)
  (uuid "00000000-0000-0000-0000-000000000501")
  (lib_symbols)
  (group "Power" (uuid "00000000-0000-0000-0000-000000000502") (members "00000000-0000-0000-0000-000000000503" "00000000-0000-0000-0000-000000000504"))
)"#;
        let imported = parse_schematic(fixture).expect("group fixture parses");
        let groups = &imported.data.sheets[0].groups;
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "Power");
        assert_eq!(groups[0].id.to_string(), "00000000-0000-0000-0000-000000000502");
        assert_eq!(groups[0].members.len(), 2);
        assert_eq!(groups[0].members[1].to_string(), "00000000-0000-0000-0000-000000000504");
        let exported = write_schematic(&imported.data).expect("group writes");
        assert!(exported.contains(
            "(group \"Power\" (uuid \"00000000-0000-0000-0000-000000000502\") (members \"00000000-0000-0000-0000-000000000503\" \"00000000-0000-0000-0000-000000000504\"))"
        ), "{exported}");
        let reopened = parse_schematic(&exported).expect("group export parses");
        assert_eq!(reopened.data.sheets[0].groups, imported.data.sheets[0].groups);
    }
}
