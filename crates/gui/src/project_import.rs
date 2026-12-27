//! Minimal non-KiCad project importers.
//!
//! The first supported format is an EAGLE XML schematic (`.sch`). Parts and
//! their first gate instance become schematic components with generated body
//! symbols. EAGLE nets, wires and boards are not converted yet; the import
//! reports that limitation instead of silently dropping data.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use core::component::{
    Component, ComponentPlacement, ComponentProperty, ComponentPropertyPlacement,
};
use core::geometry::Point;
use core::project::SchematicData;
use core::sheet::Sheet;
use core::symbol::{PinDirection, PinType, Symbol, SymbolGraphic, SymbolGraphicStyle};
use uuid::Uuid;

/// Result of one project import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ImportSummary {
    pub(crate) project_path: PathBuf,
    pub(crate) imported_components: usize,
    pub(crate) warnings: Vec<String>,
}

/// Failure while importing a non-KiCad project.
#[derive(Debug)]
pub(crate) enum ImportError {
    Io(io::Error),
    Invalid(String),
}

impl fmt::Display for ImportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "{error}"),
            Self::Invalid(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for ImportError {}

impl From<io::Error> for ImportError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<kicad_parser::ParseError> for ImportError {
    fn from(error: kicad_parser::ParseError) -> Self {
        Self::Invalid(error.to_string())
    }
}

fn invalid(message: impl Into<String>) -> ImportError {
    ImportError::Invalid(message.into())
}

/// Import an EAGLE XML schematic as a new KaiCad/KiCad project.
///
/// The project and root schematic are written beside the input file using the
/// input's file stem. Existing project files are never overwritten.
pub(crate) fn import_eagle_schematic(
    input: &Path,
    project_path: &Path,
) -> Result<ImportSummary, ImportError> {
    if !input
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("sch"))
    {
        return Err(invalid("select an EAGLE XML schematic (.sch)"));
    }
    if !project_path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("kicad_pro"))
    {
        return Err(invalid("import destination must use the .kicad_pro extension"));
    }
    if project_path.exists() {
        return Err(invalid(format!(
            "project already exists: {}",
            project_path.display()
        )));
    }
    let root_path = project_path.with_extension("kicad_sch");
    if root_path.exists() {
        return Err(invalid(format!(
            "root schematic already exists: {}",
            root_path.display()
        )));
    }
    let xml = fs::read_to_string(input)?;
    if !xml.contains("<eagle") || !xml.contains("<schematic") {
        return Err(invalid("file is not an EAGLE XML schematic"));
    }
    let parts_section = extract_block(&xml, "parts")
        .ok_or_else(|| invalid("EAGLE schematic has no <parts> section"))?;
    let mut parts: BTreeMap<String, EaglePart> = BTreeMap::new();
    for attributes in extract_tags(parts_section, "part") {
        let name = attributes.get("name").cloned().unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let library = attributes.get("library").cloned().unwrap_or_default();
        let deviceset = attributes.get("deviceset").cloned().unwrap_or_else(|| name.clone());
        let value = attributes
            .get("value")
            .cloned()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| deviceset.clone());
        parts.insert(name, EaglePart { library, deviceset, value });
    }
    if parts.is_empty() {
        return Err(invalid("EAGLE schematic has no parts to import"));
    }
    let mut instances: BTreeMap<String, EagleInstance> = BTreeMap::new();
    if let Some(instances_section) = extract_block(&xml, "instances") {
        for attributes in extract_tags(instances_section, "instance") {
            let Some(part) = attributes.get("part").cloned() else {
                continue;
            };
            if !parts.contains_key(&part) {
                continue;
            }
            instances.entry(part).or_insert_with(|| EagleInstance::from_attributes(&attributes));
        }
    }

    let project_name = project_path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "project".to_string());
    let filename = project_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "project.kicad_pro".to_string());
    let project_source = serde_json::json!({
        "meta": { "filename": filename, "version": 1 }
    })
    .to_string();
    kicad_parser::ProjectFile::parse(&project_source)?.save(project_path)?;

    let sheet_id = Uuid::new_v4();
    let mut root = Sheet { id: sheet_id, name: "Root".to_string(), ..Sheet::default() };
    let mut components = Vec::new();
    let mut symbols: Vec<Symbol> = Vec::new();
    let mut symbol_ids: BTreeMap<String, Uuid> = BTreeMap::new();
    let mut warnings = vec![
        "EAGLE nets, wires and boards are not imported yet; only parts are converted."
            .to_string(),
    ];
    let mut skipped_gates = 0usize;
    let mut grid_index = 0usize;

    if let Some(instances_section) = extract_block(&xml, "instances") {
        let total_instances = extract_tags(instances_section, "instance").len();
        if total_instances > instances.len() {
            skipped_gates = total_instances.saturating_sub(instances.len());
        }
    }

    for (part_name, part) in &parts {
        let library_id = format!("eagle:{}:{}", part.library, part.deviceset);
        let symbol_id = *symbol_ids.entry(library_id.clone()).or_insert_with(|| {
            let id = Uuid::new_v4();
            let mut symbol = Symbol {
                id,
                name: library_id.clone(),
                library: format!("eagle:{}", part.library),
                properties: vec![
                    ComponentProperty {
                        name: "Reference".to_string(),
                        value: reference_prefix(part_name),
                    },
                    ComponentProperty { name: "Value".to_string(), value: part.deviceset.clone() },
                    ComponentProperty { name: "Footprint".to_string(), value: String::new() },
                ],
                ..Symbol::default()
            };
            symbol.graphics.push(SymbolGraphic::Rectangle {
                start: Point::new(-5.08, 5.08),
                end: Point::new(5.08, -5.08),
                style: SymbolGraphicStyle::default(),
            });
            symbol.pins.push(core::symbol::Pin {
                id: Uuid::new_v4(),
                number: "1".to_string(),
                name: part.deviceset.clone(),
                electrical_type: PinType::Passive,
                position: core::symbol::PinPosition { x: -7.62, y: 0.0, angle: 0.0 },
                direction: PinDirection::Unspecified,
                ..core::symbol::Pin::default()
            });
            symbols.push(symbol);
            id
        });
        let position = match instances.get(part_name) {
            Some(instance) => Point::new(instance.x, instance.y),
            None => {
                let column = grid_index % 8;
                let row = grid_index / 8;
                grid_index += 1;
                Point::new(30.0 + column as f64 * 25.4, 30.0 + row as f64 * 25.4)
            }
        };
        if !position.x.is_finite() || !position.y.is_finite() {
            continue;
        }
        let rotation = instances.get(part_name).map(|instance| instance.rotation).unwrap_or(0.0);
        let component_id = Uuid::new_v4();
        let properties = vec![
            ComponentProperty { name: "Reference".to_string(), value: part_name.clone() },
            ComponentProperty { name: "Value".to_string(), value: part.value.clone() },
            ComponentProperty { name: "Footprint".to_string(), value: String::new() },
        ];
        let property_placements = vec![
            ComponentPropertyPlacement {
                name: "Reference".to_string(),
                position: Point::new(position.x, position.y + 7.62),
                rotation: 0.0,
                ..Default::default()
            },
            ComponentPropertyPlacement {
                name: "Value".to_string(),
                position: Point::new(position.x, position.y - 7.62),
                rotation: 0.0,
                ..Default::default()
            },
            ComponentPropertyPlacement {
                name: "Footprint".to_string(),
                position: Point::new(position.x, position.y - 10.16),
                rotation: 0.0,
                visible: false,
                ..Default::default()
            },
        ];
        components.push(Component {
            id: component_id,
            reference_designator: part_name.clone(),
            symbol_id,
            footprint_id: Uuid::nil(),
            properties,
            property_placements,
            placement: ComponentPlacement {
                position,
                rotation,
                ..ComponentPlacement::default()
            },
            library_id: library_id.clone(),
            lib_name: String::new(),
            pins: Vec::new(),
            preserved: Vec::new(),
        });
        root.components.push(component_id);
    }
    if skipped_gates > 0 {
        warnings.push(format!(
            "{skipped_gates} additional EAGLE gate instance(s) were skipped; only the first gate of each part is imported."
        ));
    }
    let imported_components = components.len();
    let data = SchematicData {
        sheets: vec![root],
        symbols,
        nets: Vec::new(),
        components,
        source: None,
    };
    kicad_parser::save_schematic(&data, &root_path)?;
    Ok(ImportSummary { project_path: project_path.to_path_buf(), imported_components, warnings })
}

struct EaglePart {
    library: String,
    deviceset: String,
    value: String,
}

struct EagleInstance {
    x: f64,
    y: f64,
    rotation: f64,
}

impl EagleInstance {
    fn from_attributes(attributes: &BTreeMap<String, String>) -> Self {
        let x = attributes.get("x").and_then(|value| value.parse::<f64>().ok()).unwrap_or(0.0);
        let y = attributes.get("y").and_then(|value| value.parse::<f64>().ok()).unwrap_or(0.0);
        let rotation = attributes
            .get("rot")
            .map(|value| {
                value
                    .chars()
                    .filter(|character| character.is_ascii_digit() || *character == '.')
                    .collect::<String>()
                    .parse::<f64>()
                    .unwrap_or(0.0)
                    .rem_euclid(360.0)
            })
            .unwrap_or(0.0);
        Self { x, y, rotation }
    }
}

fn reference_prefix(reference: &str) -> String {
    let prefix: String = reference.chars().take_while(|character| character.is_ascii_alphabetic()).collect();
    if prefix.is_empty() { "U".to_string() } else { prefix }
}

fn extract_block<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(&xml[start..end])
}

fn extract_tags(section: &str, tag: &str) -> Vec<BTreeMap<String, String>> {
    let needle = format!("<{tag}");
    let mut results = Vec::new();
    let mut offset = 0usize;
    while let Some(relative) = section[offset..].find(&needle) {
        let after_name = offset + relative + needle.len();
        let next = section[after_name..].chars().next();
        if !matches!(next, Some(character) if character.is_whitespace() || character == '>' || character == '/')
        {
            offset = after_name;
            continue;
        }
        let mut quote: Option<char> = None;
        let mut end = None;
        for (index, character) in section[after_name..].char_indices() {
            if let Some(active) = quote {
                if character == active {
                    quote = None;
                }
            } else if character == '"' || character == '\'' {
                quote = Some(character);
            } else if character == '>' {
                end = Some(after_name + index);
                break;
            }
        }
        let Some(end) = end else {
            break;
        };
        results.push(parse_attributes(&section[after_name..end]));
        offset = end + 1;
    }
    results
}

fn parse_attributes(inner: &str) -> BTreeMap<String, String> {
    let characters: Vec<char> = inner.chars().collect();
    let mut attributes = BTreeMap::new();
    let mut index = 0usize;
    while index < characters.len() {
        while index < characters.len()
            && (characters[index].is_whitespace()
                || characters[index] == '/'
                || characters[index] == '>')
        {
            index += 1;
        }
        let key_start = index;
        while index < characters.len()
            && !characters[index].is_whitespace()
            && characters[index] != '='
        {
            index += 1;
        }
        if index == key_start {
            index += 1;
            continue;
        }
        let key: String = characters[key_start..index].iter().collect();
        while index < characters.len() && characters[index].is_whitespace() {
            index += 1;
        }
        if index >= characters.len() || characters[index] != '=' {
            continue;
        }
        index += 1;
        while index < characters.len() && characters[index].is_whitespace() {
            index += 1;
        }
        if index >= characters.len() {
            break;
        }
        let value = if characters[index] == '"' || characters[index] == '\'' {
            let quote = characters[index];
            index += 1;
            let value_start = index;
            while index < characters.len() && characters[index] != quote {
                index += 1;
            }
            let value: String = characters[value_start..index].iter().collect();
            if index < characters.len() {
                index += 1;
            }
            value
        } else {
            let value_start = index;
            while index < characters.len() && !characters[index].is_whitespace() {
                index += 1;
            }
            characters[value_start..index].iter().collect()
        };
        let value = value
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&amp;", "&");
        attributes.insert(key, value);
    }
    attributes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let directory = std::env::temp_dir().join(format!("kaicad-import-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&directory).expect("create temp directory");
        directory
    }

    #[test]
    fn eagle_schematic_imports_parts_as_a_loadable_kicad_project() {
        let directory = temp_dir();
        let input = directory.join("blink.sch");
        fs::write(
            &input,
            r#"<?xml version="1.0" encoding="utf-8"?>
<eagle version="8.2.1"><drawing><schematic>
<parts>
<part name="R1" library="resistor" deviceset="R-US_" device="R0603" value="10k"/>
<part name="U1" library="logic" deviceset="74HC" device=""/>
</parts>
<sheets><sheet><instances>
<instance part="R1" gate="G$1" x="10.16" y="7.62" rot="R90"/>
<instance part="U1" gate="A" x="25.4" y="12.7"/>
</instances></sheet></sheets>
</schematic></drawing></eagle>"#,
        )
        .expect("write eagle fixture");
        let project = directory.join("blink.kicad_pro");
        let summary = import_eagle_schematic(&input, &project).expect("import eagle");
        assert_eq!(summary.imported_components, 2);
        assert!(summary.warnings.iter().any(|warning| warning.contains("nets")));
        assert!(project.is_file());
        assert!(directory.join("blink.kicad_sch").is_file());

        let bundle = kicad_parser::ProjectBundle::load(&project).expect("load imported project");
        assert_eq!(bundle.schematic.components.len(), 2);
        let resolver = bundle
            .schematic
            .components
            .iter()
            .find(|component| component.reference_designator == "R1")
            .expect("R1 component");
        assert_eq!(resolver.library_id, "eagle:resistor:R-US_");
        assert_eq!(resolver.placement.rotation, 90.0);
        assert_eq!(
            resolver.properties.iter().find(|property| property.name == "Value").map(|p| p.value.as_str()),
            Some("10k")
        );
        assert!(bundle.schematic.symbols.iter().any(|symbol| symbol.name == "eagle:logic:74HC"));
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn import_rejects_non_eagle_files_and_existing_projects() {
        let directory = temp_dir();
        let input = directory.join("not-eagle.sch");
        fs::write(&input, "<html></html>").expect("write invalid input");
        let project = directory.join("out.kicad_pro");
        let error = import_eagle_schematic(&input, &project).expect_err("invalid input fails");
        assert!(error.to_string().contains("not an EAGLE"));
        assert!(!project.exists());

        fs::write(&input, "<eagle><drawing><schematic><parts><part name=\"R1\" library=\"r\" deviceset=\"R\"/></parts></schematic></drawing></eagle>")
            .expect("write eagle");
        fs::write(&project, "{}").expect("existing project");
        let error = import_eagle_schematic(&input, &project).expect_err("existing project fails");
        assert!(error.to_string().contains("already exists"));
        let _ = fs::remove_dir_all(directory);
    }
}
