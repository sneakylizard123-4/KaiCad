//! Import and export for the supported subset of KiCad `.kicad_sch` files.
//!
//! KaiCad's schematic model covers placed components, wires, labels, junctions,
//! no-connects and hierarchical sheet symbols. Everything else that KiCad
//! stores in a schematic — library symbol graphics, bus objects, text, images,
//! instance paths — is retained as opaque source data and re-emitted on export.
//! That makes a compatibility round trip possible without pretending those
//! constructs have engineering semantics inside KaiCad.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use core::component::{
    Component, ComponentMirror, ComponentPin, ComponentPlacement, ComponentProperty,
    ComponentPropertyPlacement, DEFAULT_PROPERTY_FONT_SIZE,
};
use core::sheet::{
    Junction, Label, LabelPosition, LabelType, NoConnect, Sheet, SheetPin, Wire, WirePoint,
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

    for wire in &root.wires {
        write_wire(&mut output, wire);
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
        write_sheet(&mut output, sheet);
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
    for sheet in data.sheets.iter().filter(|sheet| sheet.parent.is_some()) {
        if sheet.file_name.is_empty() {
            continue;
        }
        let mut document = sheet_document(data, Some(sheet.id));
        document.sheets[0].parent = None;
        let child_path = base.join(&sheet.file_name);
        save_schematic(&document, &child_path)?;
    }
    Ok(())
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

fn symbol_expression(symbol: &Symbol) -> SExpr {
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
        output.push_str("  (power)\n");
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
    let _ = writeln!(
        output,
        "    (pin {electrical} {graphic} (at {} {} {}) (length {}){} (name {}) (number {}))",
        number(pin.position.x),
        number(pin.position.y),
        number(pin.position.angle),
        number(pin.length),
        if pin.visible { "" } else { " hide" },
        quote(&pin.name),
        quote(&pin.number)
    );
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
            rules.clearance = value;
        }
        if let Some(value) = number("min_track_width") {
            rules.min_track_width = value;
        }
        if let Some(value) = number("min_via_annular_width") {
            rules.min_annular_ring = value;
        }
        rules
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
    }) || item.child("hide").is_some()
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
        preserved: preserved_children(node, &["at", "size", "uuid"]),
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
            "instances" => write_rewritten_reference_node(
                output,
                &node.source,
                &component.reference_designator,
                4,
            )?,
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
    if let Some(at) = items.iter_mut().find(|item| item.head() == Some("at"))
        && let SExpr::List(at_items) = at
        && at_items.len() >= 3
    {
        let current_x = at_items[1].atom().and_then(|value| value.parse::<f64>().ok());
        let current_y = at_items[2].atom().and_then(|value| value.parse::<f64>().ok());
        if current_x != Some(placement.position.x) {
            at_items[1] = SExpr::Atom(number(placement.position.x));
        }
        if current_y != Some(placement.position.y) {
            at_items[2] = SExpr::Atom(number(placement.position.y));
        }
        if at_items.len() > 3 {
            let current_rotation = at_items[3].atom().and_then(|value| value.parse::<f64>().ok());
            if current_rotation != Some(placement.rotation) {
                at_items[3] = SExpr::Atom(number(placement.rotation));
            }
        }
    }
    set_property_effects_visibility(items, placement.visible);
}

/// Add or remove KiCad's `hide` marker on a property effects list.
fn set_property_effects_visibility(items: &mut Vec<SExpr>, visible: bool) {
    let effects_index = items.iter().position(|item| item.head() == Some("effects"));
    let effects_index = match effects_index {
        Some(index) => index,
        None if visible => return,
        None => {
            items.push(SExpr::List(vec![
                SExpr::Atom("effects".to_string()),
                SExpr::List(vec![
                    SExpr::Atom("font".to_string()),
                    SExpr::List(vec![
                        SExpr::Atom("size".to_string()),
                        SExpr::Atom(number(DEFAULT_PROPERTY_FONT_SIZE)),
                        SExpr::Atom(number(DEFAULT_PROPERTY_FONT_SIZE)),
                    ]),
                ]),
            ]));
            items.len() - 1
        }
    };
    let SExpr::List(effects) = &mut items[effects_index] else {
        return;
    };
    let has_hide = effects.iter().any(|item| item.atom() == Some("hide"));
    if visible {
        effects.retain(|item| item.atom() != Some("hide") && item.head() != Some("hide"));
    } else if !has_hide {
        effects.push(SExpr::Atom("hide".to_string()));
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
    let effects = if justify.is_empty() {
        format!("(effects (font (size {0} {0})){1}) ", number(placement.font_size), hide)
    } else {
        format!(
            "(effects (font (size {0} {0})) (justify{1}){2}) ",
            number(placement.font_size),
            justify,
            hide
        )
    };
    let _ = writeln!(
        output,
        "    (property {} {} (at {} {} {}) {})",
        quote(&property.name),
        quote(&property.value),
        number(placement.position.x),
        number(placement.position.y),
        number(placement.rotation),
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
        core::PinType::OpenCollector => "open_collector",
        core::PinType::OpenEmitter => "open_emitter",
        core::PinType::TriState => "tri_state",
        core::PinType::Free => "free",
        core::PinType::NoConnect => "no_connect",
        core::PinType::Unspecified => "unspecified",
    }
}

fn write_sheet(output: &mut String, sheet: &Sheet) {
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
    for node in &sheet.preserved {
        if node.head == "property"
            && !node.source.contains("\"Sheetname\"")
            && !node.source.contains("\"Sheetfile\"")
        {
            write_node(output, &node.source, 4);
        }
    }
    let _ = writeln!(
        output,
        "    (property \"Sheetname\" {} (at 0 0 0) (effects (font (size 1.27 1.27))))",
        quote(&sheet.name)
    );
    let _ = writeln!(
        output,
        "    (property \"Sheetfile\" {} (at 0 0 0) (effects (font (size 1.27 1.27))))",
        quote(&sheet.file_name)
    );
    for pin in &sheet.pins {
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
    let _ = writeln!(output, "    (uuid {})", quote(&sheet.id.to_string()));
    output.push_str("  )\n");
}

fn write_sheet_instances(output: &mut String, data: &core::project::SchematicData) {
    output.push_str("  (sheet_instances\n    (path \"/\" (page \"1\"))\n");
    for (page, sheet) in (2..).zip(data.sheets.iter().filter(|sheet| sheet.parent.is_some())) {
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
    use super::{load_schematic, parse_schematic, save_schematic, write_schematic};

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
        assert!(imported.warnings.iter().any(|warning| warning.contains("text")));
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
}
