//! Recursive KiCad project-bundle discovery and round-trip support.
//!
//! A KiCad project is not one file: a `.kicad_pro` points at a root
//! `.kicad_sch`, that schematic embeds child sheet symbols, and each child is a
//! separate `.kicad_sch`. A board is a separate `.kicad_pcb`. This module loads
//! that graph, merges child content into [`core::project::SchematicData`] while
//! retaining each child's source document, and can write the hierarchy back.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use core::project::SchematicData;
use core::sheet::Sheet;
use pcb::PcbDesign;
use uuid::Uuid;

use super::library_table::{LibraryTable, LibraryTableKind};
use super::schematic::{
    SchematicImport, load_schematic, merge_shared_instance_tables, write_schematic,
};
use super::{ParseError, ProjectFile, load_pcb, write_pcb};

/// A loaded KiCad project hierarchy.
#[derive(Debug, Clone)]
pub struct ProjectBundle {
    /// The `.kicad_pro` document when one was found.
    pub project: Option<ProjectFile>,
    /// Path of the project file, when present.
    pub project_path: Option<PathBuf>,
    /// Root schematic path.
    pub root_path: PathBuf,
    /// Loaded board, when a sibling `.kicad_pcb` exists.
    pub board: Option<PcbDesign>,
    /// Board path, when present.
    pub board_path: Option<PathBuf>,
    /// Project symbol library table, when present.
    pub symbol_library_table: Option<LibraryTable>,
    /// Path of the symbol library table, when present.
    pub symbol_library_table_path: Option<PathBuf>,
    /// Project footprint library table, when present.
    pub footprint_library_table: Option<LibraryTable>,
    /// Path of the footprint library table, when present.
    pub footprint_library_table_path: Option<PathBuf>,
    /// Merged schematic data. Child sheet contents live on their `Sheet`.
    pub schematic: SchematicData,
    /// Import warnings from every loaded file.
    pub warnings: Vec<String>,
}

impl ProjectBundle {
    /// Load a `.kicad_pro` or root `.kicad_sch` and recursively load siblings.
    pub fn load(input: impl AsRef<Path>) -> Result<Self, ParseError> {
        let input = input.as_ref();
        let (project, project_path, root_path) = resolve_inputs(input)?;
        let board_path = sibling_with_extension(&root_path, "kicad_pcb");
        let mut warnings = Vec::new();

        let mut root = load_schematic(&root_path)?;
        warnings.append(&mut root.warnings);
        let base = root_path.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();
        merge_children(&mut root.data, &base, &canonical(&root_path), &mut warnings)?;

        let (symbol_library_table, symbol_library_table_path) =
            load_optional_table(&base, LibraryTableKind::Symbol)?;
        let (footprint_library_table, footprint_library_table_path) =
            load_optional_table(&base, LibraryTableKind::Footprint)?;
        if let Some(table) = &symbol_library_table {
            note_missing_local_libraries(table, &base, &mut warnings);
        }
        if let Some(table) = &footprint_library_table {
            note_missing_local_libraries(table, &base, &mut warnings);
        }

        let (mut board, board_path) = match board_path {
            Some(path) if path.exists() => {
                let imported = load_pcb(&path)?;
                warnings.extend(imported.warnings);
                (Some(imported.design), Some(path))
            }
            _ => (None, None),
        };
        if let (Some(project), Some(board)) = (&project, &mut board) {
            project.apply_to_board(board);
        }

        Ok(Self {
            project,
            project_path,
            root_path,
            board,
            board_path,
            symbol_library_table,
            symbol_library_table_path,
            footprint_library_table,
            footprint_library_table_path,
            schematic: root.data,
            warnings,
        })
    }

    /// Write the project hierarchy into `output_dir`.
    ///
    /// Files keep their source names. Child sheet paths are relative to the
    /// root schematic, as KiCad expects.
    pub fn save(&self, output_dir: impl AsRef<Path>) -> Result<(), ParseError> {
        let output_dir = output_dir.as_ref();
        std::fs::create_dir_all(output_dir)?;

        if let Some(project) = &self.project {
            let name = self
                .project_path
                .as_ref()
                .and_then(|path| path.file_name())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("project.kicad_pro"));
            project.save(output_dir.join(name))?;
        }

        let root = self.root_sheet()?;
        let root_document = self.document_for(root, true);
        let root_name = self
            .root_path
            .file_name()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("project.kicad_sch"));
        write_document(&root_document, output_dir.join(root_name))?;

        let mut groups: Vec<(String, Vec<&Sheet>)> = Vec::new();
        for sheet in self.schematic.sheets.iter().filter(|sheet| sheet.parent.is_some()) {
            if sheet.source.is_none() || sheet.file_name.is_empty() {
                continue;
            }
            match groups.iter_mut().find(|(file_name, _)| *file_name == sheet.file_name) {
                Some((_, sheets)) => sheets.push(sheet),
                None => groups.push((sheet.file_name.clone(), vec![sheet])),
            }
        }
        for (file_name, instances) in groups {
            let path = output_dir.join(&file_name);
            let mut document = self.document_for(instances[0], false);
            merge_shared_instance_tables(&self.schematic, &mut document, &instances);
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            write_document(&document, path)?;
        }

        if let (Some(board), Some(path)) = (&self.board, &self.board_path) {
            let name = path.file_name().map(PathBuf::from).unwrap_or_else(|| {
                self.root_path
                    .with_extension("kicad_pcb")
                    .file_name()
                    .map(PathBuf::from)
                    .unwrap_or_default()
            });
            std::fs::write(output_dir.join(name), write_pcb(board)?)?;
        }

        for (table, path, kind) in [
            (&self.symbol_library_table, &self.symbol_library_table_path, LibraryTableKind::Symbol),
            (
                &self.footprint_library_table,
                &self.footprint_library_table_path,
                LibraryTableKind::Footprint,
            ),
        ] {
            let Some(table) = table else {
                continue;
            };
            let name = path
                .as_ref()
                .and_then(|path| path.file_name())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(kind.file_name()));
            table.save(output_dir.join(name))?;
            copy_project_local_libraries(table, &self.root_base(), output_dir)?;
        }
        Ok(())
    }

    fn root_sheet(&self) -> Result<&Sheet, ParseError> {
        self.schematic
            .sheets
            .iter()
            .find(|sheet| sheet.parent.is_none())
            .or_else(|| self.schematic.sheets.first())
            .ok_or_else(|| {
                ParseError::Unsupported("project has no root schematic sheet".to_string())
            })
    }

    fn document_for(&self, sheet: &Sheet, root: bool) -> SchematicData {
        let mut sheets = vec![sheet.clone()];
        sheets[0].parent = None;
        let direct: Vec<Sheet> = self
            .schematic
            .sheets
            .iter()
            .filter(|candidate| candidate.parent == Some(sheet.id))
            .cloned()
            .collect();
        sheets.extend(direct);

        let components = self
            .schematic
            .components
            .iter()
            .filter(|component| sheet.components.contains(&component.id))
            .cloned()
            .collect();
        SchematicData {
            sheets,
            symbols: Vec::new(),
            nets: Vec::new(),
            components,
            source: if root { self.schematic.source.clone() } else { sheet.source.clone() },
        }
    }

    /// Number of distinct schematic files represented by this bundle.
    ///
    /// Two sheet symbols can reference the same child file. Those are two
    /// instances, not two files.
    pub fn sheet_file_count(&self) -> usize {
        let files: BTreeSet<&str> = self
            .schematic
            .sheets
            .iter()
            .filter(|sheet| sheet.parent.is_some() && !sheet.file_name.is_empty())
            .map(|sheet| sheet.file_name.as_str())
            .collect();
        1 + files.len()
    }

    fn root_base(&self) -> PathBuf {
        self.root_path.parent().unwrap_or_else(|| Path::new(".")).to_path_buf()
    }
}

fn load_optional_table(
    base: &Path,
    kind: LibraryTableKind,
) -> Result<(Option<LibraryTable>, Option<PathBuf>), ParseError> {
    let path = base.join(kind.file_name());
    if !path.exists() {
        return Ok((None, None));
    }
    Ok((Some(LibraryTable::load(&path)?), Some(path)))
}

fn note_missing_local_libraries(table: &LibraryTable, base: &Path, warnings: &mut Vec<String>) {
    for entry in &table.libraries {
        let Some(relative) = kiprjmod_path(&entry.uri) else {
            continue;
        };
        let path = base.join(relative);
        if !path.exists() {
            warnings.push(format!(
                "library table entry '{}' points at missing project library: {}",
                entry.name,
                path.display()
            ));
        }
    }
}

fn copy_project_local_libraries(
    table: &LibraryTable,
    base: &Path,
    output_dir: &Path,
) -> Result<(), ParseError> {
    for entry in &table.libraries {
        let Some(relative) = kiprjmod_path(&entry.uri) else {
            continue;
        };
        let source = base.join(&relative);
        if !source.exists() {
            continue;
        }
        let destination = output_dir.join(relative);
        if canonical(&source) == canonical(&destination) {
            continue;
        }
        if source.is_dir() {
            copy_directory(&source, &destination)?;
        } else {
            if let Some(parent) = destination.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&source, &destination)?;
        }
    }
    Ok(())
}

fn kiprjmod_path(uri: &str) -> Option<PathBuf> {
    let relative = uri.strip_prefix("${KIPRJMOD}")?.trim_start_matches(['/', '\\']);
    let path = Path::new(relative);
    let mut safe = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::Normal(value) => safe.push(value),
            _ => return None,
        }
    }
    (!safe.as_os_str().is_empty()).then_some(safe)
}

fn copy_directory(source: &Path, destination: &Path) -> Result<(), ParseError> {
    std::fs::create_dir_all(destination)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_directory(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn resolve_inputs(
    input: &Path,
) -> Result<(Option<ProjectFile>, Option<PathBuf>, PathBuf), ParseError> {
    match input.extension().and_then(|extension| extension.to_str()) {
        Some("kicad_pro") => {
            let project = ProjectFile::load(input)?;
            let root = input.with_extension("kicad_sch");
            if !root.exists() {
                return Err(ParseError::Unsupported(format!(
                    "project has no sibling root schematic: {}",
                    root.display()
                )));
            }
            Ok((Some(project), Some(input.to_path_buf()), root))
        }
        Some("kicad_sch") => {
            let project_path = input.with_extension("kicad_pro");
            let project =
                if project_path.exists() { Some(ProjectFile::load(&project_path)?) } else { None };
            Ok((project, project_path.exists().then_some(project_path), input.to_path_buf()))
        }
        _ => Err(ParseError::Unsupported(
            "project bundle input must be .kicad_pro or .kicad_sch".to_string(),
        )),
    }
}

/// Load a root schematic and recursively merge its direct and nested child files.
pub(crate) fn load_schematic_hierarchy(
    path: impl AsRef<Path>,
) -> Result<SchematicImport, ParseError> {
    let path = path.as_ref();
    let mut root = load_schematic(path)?;
    let base = path.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();
    merge_children(&mut root.data, &base, &canonical(path), &mut root.warnings)?;
    Ok(root)
}

fn has_ancestor_file(
    data: &SchematicData,
    sheet_paths: &BTreeMap<Uuid, PathBuf>,
    parent_id: Uuid,
    candidate: &Path,
) -> bool {
    let mut cursor = Some(parent_id);
    let mut guard = 0usize;
    while let Some(id) = cursor {
        guard += 1;
        if guard > data.sheets.len() + 1 {
            return true;
        }
        if sheet_paths.get(&id).is_some_and(|path| path == candidate) {
            return true;
        }
        cursor = data.sheets.iter().find(|sheet| sheet.id == id).and_then(|sheet| sheet.parent);
    }
    false
}

/// Use the reference recorded for one instance path, when the file has one.
fn apply_instance_references(components: &mut [core::component::Component], instance_path: &str) {
    for component in components {
        let Some(reference) = component.instance_reference(instance_path).map(str::to_string)
        else {
            continue;
        };
        component.reference_designator = reference.clone();
        for property in &mut component.properties {
            if property.name == "Reference" {
                property.value = reference.clone();
            }
        }
    }
}

fn instance_uuid(instance_id: Uuid, kind: &str, original: Uuid) -> Uuid {
    Uuid::new_v5(&instance_id, format!("kaicad-reused-sheet|{kind}|{original}").as_bytes())
}

/// Give a repeated use of one child file its own deterministic object IDs.
///
/// The first loaded instance keeps the source UUIDs. Later instances clone
/// their objects with UUIDs derived from the sheet-symbol UUID and the source
/// UUID, so selections, wires and components do not collide.
fn remap_reused_instance(
    child_data: &mut SchematicData,
    child_root: &mut Sheet,
    instance_id: Uuid,
) {
    for (new_id, component) in
        child_root.components.iter_mut().zip(child_data.components.iter_mut())
    {
        let original = component.id;
        let remapped = instance_uuid(instance_id, "component", original);
        component.id = remapped;
        *new_id = remapped;
    }
    for wire in &mut child_root.wires {
        wire.id = instance_uuid(instance_id, "wire", wire.id);
    }
    for bus in &mut child_root.buses {
        bus.id = instance_uuid(instance_id, "bus", bus.id);
    }
    for entry in &mut child_root.bus_entries {
        entry.id = instance_uuid(instance_id, "bus-entry", entry.id);
    }
    for graphic in &mut child_root.graphics {
        match graphic {
            core::sheet::SheetGraphic::Polyline { id, .. }
            | core::sheet::SheetGraphic::Bezier { id, .. }
            | core::sheet::SheetGraphic::Rectangle { id, .. }
            | core::sheet::SheetGraphic::Circle { id, .. }
            | core::sheet::SheetGraphic::Arc { id, .. }
            | core::sheet::SheetGraphic::Text { id, .. }
            | core::sheet::SheetGraphic::TextBox { id, .. }
            | core::sheet::SheetGraphic::Image { id, .. }
            | core::sheet::SheetGraphic::Table { id, .. } => {
                *id = instance_uuid(instance_id, "graphic", *id);
            }
        }
    }
    for label in &mut child_root.labels {
        label.id = instance_uuid(instance_id, "label", label.id);
    }
    for junction in &mut child_root.junctions {
        junction.id = instance_uuid(instance_id, "junction", junction.id);
    }
    for no_connect in &mut child_root.no_connects {
        no_connect.id = instance_uuid(instance_id, "no-connect", no_connect.id);
    }
    let mut sheet_ids: BTreeMap<Uuid, Uuid> = BTreeMap::new();
    for sheet in &mut child_data.sheets {
        let remapped = instance_uuid(instance_id, "sheet", sheet.id);
        sheet_ids.insert(sheet.id, remapped);
        sheet.id = remapped;
    }
    for sheet in &mut child_data.sheets {
        if let Some(parent) = sheet.parent {
            if let Some(remapped) = sheet_ids.get(&parent) {
                sheet.parent = Some(*remapped);
            }
        }
        for child in &mut sheet.children {
            if let Some(remapped) = sheet_ids.get(child) {
                *child = *remapped;
            }
        }
    }
}

fn merge_children(
    data: &mut SchematicData,
    base: &Path,
    root_path: &Path,
    warnings: &mut Vec<String>,
) -> Result<(), ParseError> {
    let mut sheet_bases: BTreeMap<Uuid, PathBuf> = BTreeMap::new();
    let mut sheet_paths: BTreeMap<Uuid, PathBuf> = BTreeMap::new();
    let mut loaded_files: BTreeSet<PathBuf> = BTreeSet::new();
    if let Some(root) = data.sheets.iter().find(|sheet| sheet.parent.is_none()) {
        sheet_bases.insert(root.id, base.to_path_buf());
        sheet_paths.insert(root.id, root_path.to_path_buf());
    }
    let mut index = 0;
    while index < data.sheets.len() {
        let (parent_id, file_name) = {
            let sheet = &data.sheets[index];
            (sheet.parent, sheet.file_name.clone())
        };
        let Some(parent_id) = parent_id else {
            index += 1;
            continue;
        };
        if file_name.is_empty() {
            index += 1;
            continue;
        }
        let sheet_id = data.sheets[index].id;
        if !data.sheets[index].instance_pages.is_empty()
            && let Some(parent_path) =
                data.sheets[index].parent.and_then(|id| data.sheet_instance_path(id))
            && let Some(page) = data.sheets[index]
                .instance_pages
                .iter()
                .find(|entry| entry.path == parent_path)
                .map(|entry| entry.page)
        {
            data.sheets[index].page_number = Some(page);
        }
        let sheet_base = sheet_bases.get(&sheet_id).cloned().unwrap_or_else(|| base.to_path_buf());
        let path = if Path::new(&file_name).is_absolute() {
            PathBuf::from(&file_name)
        } else {
            sheet_base.join(&file_name)
        };
        if !path.exists() {
            warnings.push(format!("child sheet file is missing: {}", path.display()));
            index += 1;
            continue;
        }
        let canonical_path = canonical(&path);
        if has_ancestor_file(data, &sheet_paths, parent_id, &canonical_path) {
            warnings.push(format!("skipped recursive sheet cycle at {}", path.display()));
            index += 1;
            continue;
        }
        let reused_instance = loaded_files.contains(&canonical_path);
        loaded_files.insert(canonical_path.clone());

        let SchematicImport { data: mut child_data, warnings: mut child_warnings } =
            load_schematic(&path)?;
        warnings.append(&mut child_warnings);
        if child_data.sheets.is_empty() {
            warnings.push(format!("child schematic has no root sheet: {}", path.display()));
            index += 1;
            continue;
        }
        let mut child_root = child_data.sheets.remove(0);
        if reused_instance {
            remap_reused_instance(&mut child_data, &mut child_root, sheet_id);
        }
        if let Some(instance_path) = data.sheet_instance_path(sheet_id) {
            apply_instance_references(&mut child_data.components, &instance_path);
        }

        let components = child_root.components.clone();
        {
            let sheet = &mut data.sheets[index];
            sheet.wires = std::mem::take(&mut child_root.wires);
            sheet.buses = std::mem::take(&mut child_root.buses);
            sheet.bus_aliases = std::mem::take(&mut child_root.bus_aliases);
            sheet.bus_entries = std::mem::take(&mut child_root.bus_entries);
            sheet.graphics = std::mem::take(&mut child_root.graphics);
            sheet.labels = std::mem::take(&mut child_root.labels);
            sheet.junctions = std::mem::take(&mut child_root.junctions);
            sheet.no_connects = std::mem::take(&mut child_root.no_connects);
            sheet.components = components;
            sheet.source = child_data.source.take();
            sheet.children.clear();
        }
        sheet_paths.insert(data.sheets[index].id, canonical_path.clone());
        data.components.extend(child_data.components);
        data.symbols.extend(child_data.symbols);
        data.nets.extend(child_data.nets);

        let child_base = path.parent().unwrap_or(&sheet_base).to_path_buf();
        for mut child_sheet in child_data.sheets {
            child_sheet.parent = Some(parent_id);
            sheet_bases.insert(child_sheet.id, child_base.clone());
            data.sheets[index].children.push(child_sheet.id);
            data.sheets.push(child_sheet);
        }
        index += 1;
    }
    Ok(())
}

fn write_document(data: &SchematicData, path: PathBuf) -> Result<(), ParseError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(path, write_schematic(data)?)?;
    Ok(())
}

fn sibling_with_extension(path: &Path, extension: &str) -> Option<PathBuf> {
    let candidate = path.with_extension(extension);
    candidate.exists().then_some(candidate)
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::ProjectBundle;
    use core::sheet::Sheet;

    #[test]
    fn nested_child_sheets_resolve_relative_to_their_parent_file() {
        let directory = tempfile::tempdir().expect("temp dir");
        let root = directory.path().join("root.kicad_sch");
        let child_dir = directory.path().join("sub");
        std::fs::create_dir_all(&child_dir).expect("create sub directory");
        std::fs::write(
            &root,
            r#"(kicad_sch (version 20231120) (generator eeschema)
  (uuid "10000000-0000-0000-0000-000000000001")
  (lib_symbols)
  (sheet (at 50 50) (size 25 25)
    (property "Sheetname" "Sub" (at 50 50 0) (effects (font (size 1.27 1.27))))
    (property "Sheetfile" "sub/child2.kicad_sch" (at 50 75 0) (effects (font (size 1.27 1.27))))
    (uuid "20000000-0000-0000-0000-000000000001"))
  (sheet_instances (path "/" (page "1")))
)"#,
        )
        .expect("write root");
        std::fs::write(
            child_dir.join("child2.kicad_sch"),
            r#"(kicad_sch (version 20231120) (generator eeschema)
  (uuid "30000000-0000-0000-0000-000000000001")
  (lib_symbols)
  (sheet (at 50 50) (size 25 25)
    (property "Sheetname" "A" (at 50 50 0) (effects (font (size 1.27 1.27))))
    (property "Sheetfile" "grand.kicad_sch" (at 50 75 0) (effects (font (size 1.27 1.27))))
    (uuid "40000000-0000-0000-0000-000000000001"))
  (sheet_instances (path "/" (page "1")))
)"#,
        )
        .expect("write child");
        std::fs::write(
            child_dir.join("grand.kicad_sch"),
            r#"(kicad_sch (version 20231120) (generator eeschema)
  (uuid "50000000-0000-0000-0000-000000000001")
  (lib_symbols)
  (label "G" (at 10 10 0) (effects (font (size 1.27 1.27)))
    (uuid "60000000-0000-0000-0000-000000000001"))
  (sheet_instances (path "/" (page "1")))
)"#,
        )
        .expect("write grandchild");

        let bundle = ProjectBundle::load(&root).expect("load project");
        assert!(
            bundle.warnings.iter().all(|warning| !warning.contains("missing")),
            "unexpected missing-file warning: {:?}",
            bundle.warnings
        );
        assert!(
            bundle.schematic.sheets.iter().any(|sheet| {
                sheet.name == "A" && sheet.labels.iter().any(|label| label.name == "G")
            }),
            "nested grandchild content was not loaded: {:?}",
            bundle.schematic.sheets.iter().map(|s| s.name.clone()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn reused_sheet_file_loads_two_instances_and_saves_it_once() {
        let directory = tempfile::tempdir().expect("temp dir");
        let root = directory.path().join("root.kicad_sch");
        std::fs::write(
            &root,
            r#"(kicad_sch (version 20231120) (generator eeschema)
  (uuid "10000000-0000-0000-0000-000000000010")
  (lib_symbols)
  (bus_alias "ROOTBUS" (members "A" "B"))
  (sheet (at 50 50) (size 25 25)
    (property "Sheetname" "First" (at 50 50 0) (effects (font (size 1.27 1.27))))
    (property "Sheetfile" "channel.kicad_sch" (at 50 75 0) (effects (font (size 1.27 1.27))))
    (uuid "20000000-0000-0000-0000-000000000011"))
  (sheet (at 100 50) (size 25 25)
    (property "Sheetname" "Second" (at 100 50 0) (effects (font (size 1.27 1.27))))
    (property "Sheetfile" "channel.kicad_sch" (at 100 75 0) (effects (font (size 1.27 1.27))))
    (uuid "20000000-0000-0000-0000-000000000012"))
  (sheet_instances (path "/" (page "1")))
)"#,
        )
        .expect("write root");
        std::fs::write(
            directory.path().join("channel.kicad_sch"),
            r#"(kicad_sch (version 20231120) (generator eeschema)
  (uuid "30000000-0000-0000-0000-000000000013")
  (lib_symbols)
  (bus_alias "CTRL" (members "EN" "RST"))
  (bus (pts (xy 0 0) (xy 10 0)) (stroke (width 0)) (uuid "30000000-0000-0000-0000-000000000014"))
  (symbol (lib_id "Device:R") (at 5 5 0) (unit 1)
    (property "Reference" "R1" (at 5 5 0) (effects (font (size 1.27 1.27))))
    (property "Value" "1k" (at 5 5 0))
    (uuid "30000000-0000-0000-0000-000000000015"))
  (sheet_instances (path "/" (page "1")))
)"#,
        )
        .expect("write channel");

        let bundle = ProjectBundle::load(&root).expect("load project");
        assert!(
            bundle.warnings.iter().all(|warning| !warning.contains("cycle")),
            "reused sheet was treated as a cycle: {:?}",
            bundle.warnings
        );
        let instances: Vec<&Sheet> =
            bundle.schematic.sheets.iter().filter(|sheet| sheet.parent.is_some()).collect();
        assert_eq!(instances.len(), 2);
        assert_ne!(instances[0].id, instances[1].id);
        assert_eq!(instances[0].file_name, "channel.kicad_sch");
        assert_eq!(instances[1].file_name, "channel.kicad_sch");
        assert_eq!(instances[0].components.len(), 1);
        assert_eq!(instances[1].components.len(), 1);
        assert_ne!(instances[0].components[0], instances[1].components[0]);
        assert_eq!(instances[0].buses.len(), 1);
        assert_eq!(instances[1].buses.len(), 1);
        assert_ne!(instances[0].buses[0].id, instances[1].buses[0].id);
        assert_eq!(instances[0].bus_aliases.len(), 1);
        assert_eq!(instances[0].bus_aliases[0].name, "CTRL");
        assert_eq!(instances[0].bus_aliases[0].members, vec!["EN", "RST"]);
        assert_eq!(instances[1].bus_aliases.len(), 1);
        let root_sheet = bundle
            .schematic
            .sheets
            .iter()
            .find(|sheet| sheet.parent.is_none())
            .expect("root sheet");
        assert_eq!(root_sheet.bus_aliases.len(), 1);
        assert_eq!(root_sheet.bus_aliases[0].name, "ROOTBUS");
        assert_eq!(bundle.sheet_file_count(), 2);

        let output = tempfile::tempdir().expect("output dir");
        bundle.save(output.path()).expect("save bundle");
        let child_files: Vec<_> = std::fs::read_dir(output.path())
            .expect("read output")
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "kicad_sch"))
            .collect();
        assert_eq!(child_files.len(), 2, "root plus one shared child file");
        let reopened = ProjectBundle::load(output.path().join("root.kicad_sch")).expect("reopen");
        let reopened_instances: Vec<&Sheet> =
            reopened.schematic.sheets.iter().filter(|sheet| sheet.parent.is_some()).collect();
        assert_eq!(reopened_instances.len(), 2);
        assert!(
            reopened_instances
                .iter()
                .all(|sheet| sheet.bus_aliases.len() == 1 && sheet.bus_aliases[0].name == "CTRL")
        );
        let reopened_root = reopened
            .schematic
            .sheets
            .iter()
            .find(|sheet| sheet.parent.is_none())
            .expect("root sheet");
        assert_eq!(reopened_root.bus_aliases.len(), 1);
        assert_eq!(reopened_root.bus_aliases[0].name, "ROOTBUS");
    }

    #[test]
    fn reused_sheet_instance_references_load_and_save_per_path() {
        let directory = tempfile::tempdir().expect("temp dir");
        let root = directory.path().join("root.kicad_sch");
        std::fs::write(
            &root,
            r#"(kicad_sch (version 20260306) (generator eeschema)
  (uuid "10000000-0000-0000-0000-000000000020")
  (lib_symbols (symbol "Device:R" (property "Reference" "R")))
  (sheet (at 50 50) (size 25 25)
    (property "Sheetname" "First" (at 50 50 0))
    (property "Sheetfile" "channel.kicad_sch" (at 50 75 0))
    (instances (project "demo" (path "/10000000-0000-0000-0000-000000000020" (page "2"))))
    (uuid "20000000-0000-0000-0000-000000000021"))
  (sheet (at 100 50) (size 25 25)
    (property "Sheetname" "Second" (at 100 50 0))
    (property "Sheetfile" "channel.kicad_sch" (at 100 75 0))
    (instances (project "demo" (path "/10000000-0000-0000-0000-000000000020" (page "3"))))
    (uuid "20000000-0000-0000-0000-000000000022"))
  (sheet_instances (path "/" (page "1")))
)"#,
        )
        .expect("write root");
        std::fs::write(
            directory.path().join("channel.kicad_sch"),
            r#"(kicad_sch (version 20260306) (generator eeschema)
  (uuid "30000000-0000-0000-0000-000000000023")
  (lib_symbols (symbol "Device:R" (property "Reference" "R")))
  (symbol (lib_id "Device:R") (at 5 5 0) (unit 1)
    (property "Reference" "R101" (at 5 5 0) (effects (font (size 1.27 1.27))))
    (property "Value" "1k" (at 5 5 0))
    (instances (project "demo"
      (path "/10000000-0000-0000-0000-000000000020/20000000-0000-0000-0000-000000000021" (reference "R101") (unit 1))
      (path "/10000000-0000-0000-0000-000000000020/20000000-0000-0000-0000-000000000022" (reference "R201") (unit 1))))
    (uuid "30000000-0000-0000-0000-000000000024"))
)"#,
        )
        .expect("write channel");

        let mut bundle = ProjectBundle::load(&root).expect("load project");
        let root_id = bundle
            .schematic
            .sheets
            .iter()
            .find(|sheet| sheet.parent.is_none())
            .expect("root sheet")
            .id;
        let instances: Vec<&Sheet> =
            bundle.schematic.sheets.iter().filter(|sheet| sheet.parent.is_some()).collect();
        assert_eq!(instances.len(), 2);
        let first_path = format!("/{root_id}/20000000-0000-0000-0000-000000000021");
        let second_path = format!("/{root_id}/20000000-0000-0000-0000-000000000022");
        assert_eq!(
            bundle.schematic.sheet_instance_path(instances[0].id).as_deref(),
            Some(first_path.as_str())
        );
        assert_eq!(
            bundle.schematic.sheet_instance_path(instances[1].id).as_deref(),
            Some(second_path.as_str())
        );
        let first_id = bundle.schematic.sheets[1].components[0];
        let second_id = bundle.schematic.sheets[2].components[0];
        let reference_of = |bundle: &ProjectBundle, id| {
            bundle
                .schematic
                .components
                .iter()
                .find(|component| component.id == id)
                .expect("component")
                .reference_designator
                .clone()
        };
        assert_eq!(reference_of(&bundle, first_id), "R101");
        assert_eq!(reference_of(&bundle, second_id), "R201");

        let second_index = bundle
            .schematic
            .components
            .iter()
            .position(|component| component.id == second_id)
            .expect("second component");
        bundle.schematic.components[second_index].reference_designator = "R301".to_string();

        let output = tempfile::tempdir().expect("output dir");
        bundle.save(output.path()).expect("save bundle");
        let child = std::fs::read_to_string(output.path().join("channel.kicad_sch"))
            .expect("saved child file");
        assert!(child.contains(&format!("(path \"{first_path}\" (reference \"R101\")")), "{child}");
        assert!(
            child.contains(&format!("(path \"{second_path}\" (reference \"R301\")")),
            "{child}"
        );
        let reopened = ProjectBundle::load(output.path().join("root.kicad_sch")).expect("reopen");
        let reopened_first = reopened.schematic.sheets[1].components[0];
        let reopened_second = reopened.schematic.sheets[2].components[0];
        assert_eq!(reference_of(&reopened, reopened_first), "R101");
        assert_eq!(reference_of(&reopened, reopened_second), "R301");

        let hierarchy_dir = tempfile::tempdir().expect("hierarchy dir");
        let hierarchy_root = hierarchy_dir.path().join("root.kicad_sch");
        crate::save_schematic_hierarchy(&bundle.schematic, &hierarchy_root)
            .expect("save hierarchy");
        let hierarchy_child =
            std::fs::read_to_string(hierarchy_dir.path().join("channel.kicad_sch"))
                .expect("saved hierarchy child");
        assert!(
            hierarchy_child.contains(&format!("(path \"{second_path}\" (reference \"R301\")")),
            "{hierarchy_child}"
        );
        let hierarchy_reopened = ProjectBundle::load(&hierarchy_root).expect("reopen hierarchy");
        let reopened_first = hierarchy_reopened.schematic.sheets[1].components[0];
        let reopened_second = hierarchy_reopened.schematic.sheets[2].components[0];
        assert_eq!(reference_of(&hierarchy_reopened, reopened_first), "R101");
        assert_eq!(reference_of(&hierarchy_reopened, reopened_second), "R301");
    }
}
