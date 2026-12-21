// SPDX-License-Identifier: GPL-3.0-or-later

//! Headless recent-document and recent-project state for KaiCad Studio.
//!
//! Recent board/schematic documents remain session-local. KiCad-style project
//! history supports explicit persistence without affecting editor documents.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Maximum number of documents shown in the launcher.
pub const MAX_RECENT_DOCUMENTS: usize = 8;

/// Editor associated with a recent document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LauncherDocumentKind {
    Board,
    Schematic,
}

/// One document entry in the launcher's session history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentDocument {
    pub kind: LauncherDocumentKind,
    pub path: PathBuf,
}

/// Most-recent-first document history shown by the launcher.
#[derive(Debug, Default)]
pub struct RecentDocuments {
    entries: Vec<RecentDocument>,
}

impl RecentDocuments {
    /// Record a successfully opened or saved document.
    ///
    /// Reopening a path moves it to the front instead of duplicating it.
    pub fn remember(&mut self, kind: LauncherDocumentKind, path: impl AsRef<Path>) {
        let path = path.as_ref();
        self.entries.retain(|entry| entry.path != path);
        self.entries.insert(0, RecentDocument { kind, path: path.to_path_buf() });
        self.entries.truncate(MAX_RECENT_DOCUMENTS);
    }

    /// Session documents ordered from most to least recently used.
    pub fn entries(&self) -> &[RecentDocument] {
        &self.entries
    }

    /// Forget every session document entry.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Maximum number of projects retained by the Project Manager's Open Recent menu.
pub const MAX_RECENT_PROJECTS: usize = 10;

/// Most-recent-first `.kicad_pro` history, matching KiCad's FILE_HISTORY order.
#[derive(Debug, Default)]
pub struct RecentProjects {
    entries: Vec<PathBuf>,
}

impl RecentProjects {
    pub fn remember(&mut self, path: impl AsRef<Path>) {
        let path = path.as_ref();
        self.entries.retain(|entry| entry != path);
        self.entries.insert(0, path.to_path_buf());
        self.entries.truncate(MAX_RECENT_PROJECTS);
    }

    pub fn entries(&self) -> &[PathBuf] {
        &self.entries
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn load(path: impl AsRef<Path>) -> io::Result<Self> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error),
        };
        let paths: Vec<PathBuf> = serde_json::from_str(&text)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let mut projects = Self::default();
        for path in paths.into_iter().rev() {
            projects.remember(path);
        }
        Ok(projects)
    }

    pub fn save(&self, path: impl AsRef<Path>) -> io::Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(&self.entries)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let temporary = path.with_extension("json.tmp");
        fs::write(&temporary, format!("{text}\n"))?;
        fs::rename(temporary, path)
    }
}

/// Deterministic sibling backup path used before overwriting a schematic.
pub fn schematic_backup_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "schematic.kicad_sch".to_string());
    path.with_file_name(format!("{name}.bak"))
}

/// Copy an existing schematic to its backup path before saving over it.
///
/// No backup is made when the target does not exist yet.
pub fn backup_schematic_file(path: &Path) -> io::Result<Option<PathBuf>> {
    if !path.is_file() {
        return Ok(None);
    }
    let backup = schematic_backup_path(path);
    fs::copy(path, &backup)?;
    Ok(Some(backup))
}

/// Deterministic hidden sibling path used for autosave snapshots.
pub fn schematic_autosave_path(path: &Path) -> PathBuf {
    let name = path
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "schematic".to_string());
    path.with_file_name(format!(".{name}.autosave.kicad_sch"))
}

/// Remove a stale autosave snapshot after a successful explicit save.
pub fn clear_schematic_autosave(path: &Path) -> io::Result<()> {
    let autosave = schematic_autosave_path(path);
    match fs::remove_file(autosave) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schematic_backup_and_autosave_paths_are_deterministic() {
        let directory =
            std::env::temp_dir().join(format!("kaicad-backup-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&directory).expect("create temp directory");
        let schematic = directory.join("root.kicad_sch");
        assert_eq!(schematic_backup_path(&schematic), directory.join("root.kicad_sch.bak"));
        assert_eq!(schematic_autosave_path(&schematic), directory.join(".root.autosave.kicad_sch"));
        fs::write(&schematic, "first").expect("write original");
        let backup =
            backup_schematic_file(&schematic).expect("backup succeeds").expect("file existed");
        assert_eq!(fs::read_to_string(&backup).expect("read backup"), "first");
        fs::write(&schematic, "second").expect("write new content");
        backup_schematic_file(&schematic).expect("second backup succeeds");
        assert_eq!(fs::read_to_string(&backup).expect("read backup"), "second");
        let missing = directory.join("missing.kicad_sch");
        assert!(backup_schematic_file(&missing).expect("missing is fine").is_none());
        fs::remove_dir_all(directory).expect("clean temp directory");
    }

    #[test]
    fn recent_documents_are_unique_and_most_recent_first() {
        let mut documents = RecentDocuments::default();
        documents.remember(LauncherDocumentKind::Board, "first.kicad_pcb");
        documents.remember(LauncherDocumentKind::Schematic, "root.kicad_sch");
        documents.remember(LauncherDocumentKind::Board, "first.kicad_pcb");

        assert_eq!(documents.entries().len(), 2);
        assert_eq!(documents.entries()[0].path, PathBuf::from("first.kicad_pcb"));
        assert_eq!(documents.entries()[1].path, PathBuf::from("root.kicad_sch"));
    }

    #[test]
    fn recent_document_history_is_bounded() {
        let mut documents = RecentDocuments::default();
        for index in 0..MAX_RECENT_DOCUMENTS + 2 {
            documents.remember(LauncherDocumentKind::Board, format!("board-{index}.kicad_pcb"));
        }

        assert_eq!(documents.entries().len(), MAX_RECENT_DOCUMENTS);
        assert_eq!(
            documents.entries().first().map(|entry| entry.path.as_path()),
            Some(Path::new("board-9.kicad_pcb"))
        );
        assert!(
            !documents.entries().iter().any(|entry| entry.path == Path::new("board-0.kicad_pcb"))
        );
    }

    #[test]
    fn recent_projects_are_unique_bounded_and_persistent() {
        let path = std::env::temp_dir()
            .join(format!("kaicad-recent-projects-{}.json", uuid::Uuid::new_v4()));
        let mut projects = RecentProjects::default();
        for index in 0..MAX_RECENT_PROJECTS + 2 {
            projects.remember(format!("project-{index}.kicad_pro"));
        }
        projects.remember("project-8.kicad_pro");
        assert_eq!(projects.entries().len(), MAX_RECENT_PROJECTS);
        assert_eq!(projects.entries()[0], PathBuf::from("project-8.kicad_pro"));
        projects.save(&path).expect("save project history");

        let loaded = RecentProjects::load(&path).expect("load project history");
        assert_eq!(loaded.entries(), projects.entries());
        projects.clear();
        assert!(projects.entries().is_empty());
        fs::remove_file(path).expect("remove test history");
    }
}
