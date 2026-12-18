//! Native file selection for the launcher and document dialogs.
//!
//! The desktop backend uses the operating system's file chooser through
//! `rfd` (XDG desktop portal on Linux, common dialogs on Windows and macOS).
//! Tests inject a small handler so dialog flows can be exercised headlessly
//! without opening a native window.

use std::path::PathBuf;

/// Parameters for one native open or save dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FilePickerRequest {
    pub(crate) title: String,
    pub(crate) filter_name: String,
    pub(crate) extensions: Vec<String>,
    pub(crate) directory: Option<PathBuf>,
    pub(crate) file_name: Option<String>,
    pub(crate) save: bool,
}

impl FilePickerRequest {
    fn run_native(&self) -> Option<PathBuf> {
        let extensions: Vec<&str> = self.extensions.iter().map(String::as_str).collect();
        let mut dialog = rfd::FileDialog::new()
            .set_title(&self.title)
            .add_filter(&self.filter_name, &extensions);
        if let Some(directory) = &self.directory {
            if !directory.as_os_str().is_empty() {
                dialog = dialog.set_directory(directory);
            }
        }
        if let Some(file_name) = &self.file_name {
            if !file_name.is_empty() {
                dialog = dialog.set_file_name(file_name);
            }
        }
        if self.save { dialog.save_file() } else { dialog.pick_file() }
    }
}

type PickerHandler = Box<dyn FnMut(&FilePickerRequest) -> Option<PathBuf>>;

/// Dialog backend attached to [`crate::StudioApp`].
pub(crate) struct FilePicker {
    handler: Option<PickerHandler>,
}

impl FilePicker {
    /// Use the operating system's native file dialog.
    pub(crate) fn native() -> Self {
        Self { handler: None }
    }

    /// A picker that always cancels, used by headless tests unless a fake is
    /// installed explicitly.
    pub(crate) fn disabled() -> Self {
        Self { handler: Some(Box::new(|_| None)) }
    }

    /// Replace the native dialog with a deterministic handler.
    #[cfg(test)]
    pub(crate) fn fake(
        handler: impl FnMut(&FilePickerRequest) -> Option<PathBuf> + 'static,
    ) -> Self {
        Self { handler: Some(Box::new(handler)) }
    }

    /// Ask the user for a path. `None` means cancelled or unavailable.
    pub(crate) fn pick(&mut self, request: &FilePickerRequest) -> Option<PathBuf> {
        match &mut self.handler {
            Some(handler) => handler(request),
            None => request.run_native(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_picker_records_request_and_returns_selected_path() {
        let mut picker = FilePicker::fake(|request| {
            assert_eq!(request.title, "Open KiCad schematic");
            assert_eq!(request.extensions, ["kicad_sch"]);
            assert!(!request.save);
            Some(PathBuf::from("/tmp/selected.kicad_sch"))
        });
        let request = FilePickerRequest {
            title: "Open KiCad schematic".to_string(),
            filter_name: "KiCad Schematic".to_string(),
            extensions: vec!["kicad_sch".to_string()],
            directory: None,
            file_name: None,
            save: false,
        };
        assert_eq!(picker.pick(&request), Some(PathBuf::from("/tmp/selected.kicad_sch")));
    }

    #[test]
    fn disabled_picker_cancels_without_running_a_dialog() {
        let mut picker = FilePicker::disabled();
        let request = FilePickerRequest {
            title: "Open Project".to_string(),
            filter_name: "KiCad Project".to_string(),
            extensions: vec!["kicad_pro".to_string()],
            directory: None,
            file_name: None,
            save: false,
        };
        assert_eq!(picker.pick(&request), None);
    }
}
