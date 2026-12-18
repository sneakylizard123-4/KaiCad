//! Project Files tree derived from a loaded [`ProjectBundle`].
//!
//! The project manager lists the project settings file, the root schematic and
//! its child sheets, the board and the project library tables. Paths are
//! resolved once here so the UI only deals with display rows and activation.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use kicad_parser::ProjectBundle;
use uuid::Uuid;

/// Kind of file or document shown in the Project Files pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProjectTreeEntryKind {
    Project,
    Schematic,
    Board,
    SymbolLibraryTable,
    FootprintLibraryTable,
}

/// One row in the Project Files pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProjectTreeEntry {
    pub(crate) label: String,
    pub(crate) path: PathBuf,
    pub(crate) kind: ProjectTreeEntryKind,
    pub(crate) depth: usize,
    pub(crate) detail: String,
}

/// Project hierarchy shown in the launcher's Project Files pane.
#[derive(Debug, Clone)]
pub(crate) struct ProjectTree {
    pub(crate) root_schematic_path: PathBuf,
    pub(crate) entries: Vec<ProjectTreeEntry>,
    pub(crate) warnings: Vec<String>,
}

impl ProjectTree {
    /// Build the tree from a loaded KiCad project bundle.
    pub(crate) fn from_bundle(bundle: &ProjectBundle) -> Self {
        let project_path = bundle.project_path.clone().unwrap_or_else(|| bundle.root_path.clone());
        let base = bundle
            .root_path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let mut entries = vec![ProjectTreeEntry {
            label: file_name(&project_path),
            path: project_path.clone(),
            kind: ProjectTreeEntryKind::Project,
            depth: 0,
            detail: "Project settings".to_string(),
        }];

        let sheets = &bundle.schematic.sheets;
        let root_sheet =
            sheets.iter().find(|sheet| sheet.parent.is_none()).or_else(|| sheets.first());
        let mut visited = HashSet::new();
        if let Some(root_sheet) = root_sheet {
            visited.insert(root_sheet.id);
            entries.push(ProjectTreeEntry {
                label: file_name(&bundle.root_path),
                path: bundle.root_path.clone(),
                kind: ProjectTreeEntryKind::Schematic,
                depth: 0,
                detail: format!("Root sheet: {}", root_sheet.name),
            });
            push_child_sheets(&mut entries, sheets, root_sheet.id, 1, base, &mut visited);
        }
        // Include any orphaned sheet references rather than silently hiding them.
        for sheet in
            sheets.iter().filter(|sheet| sheet.parent.is_some() && !sheet.file_name.is_empty())
        {
            if !visited.insert(sheet.id) {
                continue;
            }
            let path = resolve_child_path(base, &sheet.file_name);
            entries.push(ProjectTreeEntry {
                label: file_name(&path),
                path,
                kind: ProjectTreeEntryKind::Schematic,
                depth: 1,
                detail: format!("Sheet: {}", sheet.name),
            });
        }

        if let Some(board_path) = &bundle.board_path {
            entries.push(ProjectTreeEntry {
                label: file_name(board_path),
                path: board_path.clone(),
                kind: ProjectTreeEntryKind::Board,
                depth: 0,
                detail: "PCB board (schematic-only build)".to_string(),
            });
        }
        if let (Some(table), Some(path)) =
            (&bundle.symbol_library_table, &bundle.symbol_library_table_path)
        {
            entries.push(ProjectTreeEntry {
                label: file_name(path),
                path: path.clone(),
                kind: ProjectTreeEntryKind::SymbolLibraryTable,
                depth: 0,
                detail: format!(
                    "Symbol library table ({} librar{})",
                    table.libraries.len(),
                    if table.libraries.len() == 1 { "y" } else { "ies" }
                ),
            });
        }
        if let (Some(table), Some(path)) =
            (&bundle.footprint_library_table, &bundle.footprint_library_table_path)
        {
            entries.push(ProjectTreeEntry {
                label: file_name(path),
                path: path.clone(),
                kind: ProjectTreeEntryKind::FootprintLibraryTable,
                depth: 0,
                detail: format!(
                    "Footprint library table ({} librar{})",
                    table.libraries.len(),
                    if table.libraries.len() == 1 { "y" } else { "ies" }
                ),
            });
        }

        Self {
            root_schematic_path: bundle.root_path.clone(),
            entries,
            warnings: bundle.warnings.clone(),
        }
    }

    /// Number of schematic files (root and children) in the tree.
    pub(crate) fn schematic_count(&self) -> usize {
        self.entries.iter().filter(|entry| entry.kind == ProjectTreeEntryKind::Schematic).count()
    }

    fn board_count(&self) -> usize {
        self.entries.iter().filter(|entry| entry.kind == ProjectTreeEntryKind::Board).count()
    }

    fn library_table_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| {
                matches!(
                    entry.kind,
                    ProjectTreeEntryKind::SymbolLibraryTable
                        | ProjectTreeEntryKind::FootprintLibraryTable
                )
            })
            .count()
    }

    /// Short human-readable summary for status messages.
    pub(crate) fn summary(&self) -> String {
        let mut parts = vec![format!("{} schematic file(s)", self.schematic_count())];
        if self.board_count() > 0 {
            parts.push("board".to_string());
        }
        let tables = self.library_table_count();
        if tables > 0 {
            parts.push(format!("{tables} library table(s)"));
        }
        parts.join(", ")
    }
}

fn push_child_sheets(
    entries: &mut Vec<ProjectTreeEntry>,
    sheets: &[core::sheet::Sheet],
    parent_id: Uuid,
    depth: usize,
    base: &Path,
    visited: &mut HashSet<Uuid>,
) {
    for sheet in sheets.iter().filter(|sheet| sheet.parent == Some(parent_id)) {
        if !visited.insert(sheet.id) || sheet.file_name.is_empty() {
            continue;
        }
        let path = resolve_child_path(base, &sheet.file_name);
        entries.push(ProjectTreeEntry {
            label: file_name(&path),
            path,
            kind: ProjectTreeEntryKind::Schematic,
            depth,
            detail: format!("Sheet: {}", sheet.name),
        });
        push_child_sheets(entries, sheets, sheet.id, depth + 1, base, visited);
    }
}

fn resolve_child_path(base: &Path, file_name: &str) -> PathBuf {
    let path = Path::new(file_name);
    if path.is_absolute() { path.to_path_buf() } else { base.join(path) }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}
