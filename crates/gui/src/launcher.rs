// SPDX-License-Identifier: GPL-3.0-or-later

//! Headless recent-document state for the KaiCad Studio launcher.
//!
//! Recent documents are deliberately session-local: starting KaiCad Studio
//! never reads or writes configuration files as a side effect.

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
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
