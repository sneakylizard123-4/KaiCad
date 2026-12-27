//! KiCad project templates: discovery, metadata and project creation.
//!
//! The layout follows `kicad/project_template.cpp` at upstream commit
//! `d38a98fc41`. A template is a directory with a `meta/info.html` file whose
//! `<title>` names the template. Project creation copies every other file and
//! replaces the template project basename with the new project name.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub(crate) const TEMPLATE_META_DIR: &str = "meta";
pub(crate) const TEMPLATE_INFO_FILE: &str = "info.html";
pub(crate) const DEFAULT_TEMPLATE_NAME: &str = "default";

/// One discovered KiCad project template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProjectTemplate {
    pub(crate) path: PathBuf,
    pub(crate) title: String,
    pub(crate) description: String,
}

/// Stable built-in template root, independent of `KICAD_USER_TEMPLATE_DIR`.
pub(crate) fn default_user_template_dir() -> Option<PathBuf> {
    if let Some(config) = env::var_os("XDG_CONFIG_HOME") {
        return Some(PathBuf::from(config).join("kicad/10.0/templates"));
    }
    env::var_os("HOME").map(|home| PathBuf::from(home).join(".config/kicad/10.0/templates"))
}

/// Template roots in KiCad search order.
pub(crate) fn template_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for key in [
        "KICAD_USER_TEMPLATE_DIR",
        "KICAD10_TEMPLATE_DIR",
        "KICAD_TEMPLATE_DIR",
        "KICAD_PTEMPLATES",
    ] {
        if let Some(value) = env::var_os(key) {
            let path = PathBuf::from(value);
            if !path.as_os_str().is_empty() {
                push_unique(&mut roots, path);
            }
        }
    }
    if let Some(path) = default_user_template_dir() {
        push_unique(&mut roots, path);
    }
    if let Ok(executable) = env::current_exe() {
        if let Some(prefix) = executable.parent().and_then(Path::parent) {
            for suffix in ["share/kicad/template", "share/kaicad/template"] {
                let path = prefix.join(suffix);
                if path.is_dir() {
                    push_unique(&mut roots, path);
                }
            }
        }
    }
    for path in ["/usr/share/kicad/template", "/usr/local/share/kicad/template"] {
        let path = PathBuf::from(path);
        if path.is_dir() {
            push_unique(&mut roots, path);
        }
    }
    roots
}

fn push_unique(roots: &mut Vec<PathBuf>, path: PathBuf) {
    if !roots.contains(&path) {
        roots.push(path);
    }
}

/// Create the built-in default template under `base` when missing.
pub(crate) fn ensure_default_template(base: &Path) -> io::Result<PathBuf> {
    let template = base.join(DEFAULT_TEMPLATE_NAME);
    let meta = template.join(TEMPLATE_META_DIR);
    fs::create_dir_all(&meta)?;
    let info = meta.join(TEMPLATE_INFO_FILE);
    if !info.is_file() {
        fs::write(
            &info,
            "<html><head><title>Default</title></head><body>\
             <h3>Default KiCad project template.</h3></body></html>\n",
        )?;
    }
    let project = template.join("default.kicad_pro");
    if !project.is_file() {
        fs::write(&project, "{\n  \"meta\": {\n    \"version\": 1\n  }\n}\n")?;
    }
    Ok(template)
}

/// Discover templates in all configured roots, seeding the built-in default.
pub(crate) fn discover_templates() -> Vec<ProjectTemplate> {
    if let Some(base) = default_user_template_dir() {
        let _ = ensure_default_template(&base);
    }
    discover_templates_in(&template_roots())
}

/// Discover templates in explicit roots. A root can be one template or a
/// directory of template subdirectories.
pub(crate) fn discover_templates_in(roots: &[PathBuf]) -> Vec<ProjectTemplate> {
    let mut templates = Vec::new();
    for root in roots {
        let mut candidates = Vec::new();
        if is_valid_template(root) {
            candidates.push(root.clone());
        } else if let Ok(entries) = fs::read_dir(root) {
            let mut paths: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect();
            paths.sort();
            for path in paths {
                if is_valid_template(&path) {
                    candidates.push(path);
                }
            }
        }
        for path in candidates {
            if templates.iter().any(|template: &ProjectTemplate| template.path == path) {
                continue;
            }
            let html = fs::read_to_string(path.join(TEMPLATE_META_DIR).join(TEMPLATE_INFO_FILE))
                .unwrap_or_default();
            let title = template_title(&html, &path);
            let description = html_to_text(&html);
            templates.push(ProjectTemplate { path, title, description });
        }
    }
    templates
}

/// Whether `path` has the required `meta/info.html` template metadata.
pub(crate) fn is_valid_template(path: &Path) -> bool {
    path.is_dir() && path.join(TEMPLATE_META_DIR).join(TEMPLATE_INFO_FILE).is_file()
}

/// Extract the template title from `<title>`; fall back to the directory name.
pub(crate) fn template_title(html: &str, path: &Path) -> String {
    let lower = html.to_ascii_lowercase();
    if let Some(start) = lower.find("<title>") {
        let content_start = start + "<title>".len();
        let tail = &lower[content_start..];
        if let Some(end) = tail.find("</title>") {
            let title = decode_html_entities(&html[content_start..content_start + end])
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if !title.is_empty() {
                return title;
            }
        }
    }
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Template".to_string())
}

/// Convert the template's small HTML info page to plain preview text.
pub(crate) fn html_to_text(html: &str) -> String {
    let mut text = String::new();
    let mut in_tag = false;
    for character in html.chars() {
        match character {
            '<' => {
                in_tag = true;
                text.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => text.push(character),
            _ => {}
        }
    }
    decode_html_entities(&text).split_whitespace().collect::<Vec<_>>().join(" ")
}

fn decode_html_entities(text: &str) -> String {
    text.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// Copy a template into a new project and rename template-basename files.
///
/// The metadata directory, git data, backups, caches and lock files are not
/// copied. Existing destination files are never overwritten.
pub(crate) fn create_project_from_template(
    template: &Path,
    project_path: &Path,
) -> io::Result<Vec<PathBuf>> {
    if !is_valid_template(template) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("not a KiCad project template: {}", template.display()),
        ));
    }
    let project_name = project_path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|stem| !stem.is_empty())
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "project path has no file name")
        })?;
    let mut files = Vec::new();
    collect_template_files(template, template, &mut files)?;
    files.sort();
    if files.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "template contains no project files to copy",
        ));
    }
    let basename = template_basename(template, &files);
    let destination_dir = project_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut copied = Vec::new();
    for source in files {
        let relative = source.strip_prefix(template).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "template file escaped template root")
        })?;
        let relative = rename_template_path(relative, &basename, &project_name);
        let destination = destination_dir.join(relative);
        if destination.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("destination file already exists: {}", destination.display()),
            ));
        }
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&source, &destination)?;
        copied.push(destination);
    }
    Ok(copied)
}

fn collect_template_files(root: &Path, dir: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.filter_map(Result::ok).collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            if dir == root && name == TEMPLATE_META_DIR {
                continue;
            }
            if name == ".git" || name.ends_with("-backups") {
                continue;
            }
            collect_template_files(root, &path, files)?;
        } else if file_type.is_file()
            && name != "fp-info-cache"
            && !name.starts_with('~')
            && !name.ends_with(".lck")
        {
            files.push(path);
        }
    }
    Ok(())
}

fn template_basename(template: &Path, files: &[PathBuf]) -> String {
    let mut basename: Option<String> = None;
    let mut multiple = false;
    for file in files {
        let name = file.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let is_project = name.ends_with(".kicad_pro")
            || (name.ends_with(".pro") && !name.ends_with(".kicad_pro"));
        if !is_project {
            continue;
        }
        let stem = Path::new(&name)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(existing) = &basename {
            if existing != &stem {
                multiple = true;
            }
        } else {
            basename = Some(stem);
        }
    }
    if multiple {
        return directory_name(template);
    }
    basename.filter(|value| !value.is_empty()).unwrap_or_else(|| directory_name(template))
}

fn directory_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn rename_template_path(relative: &Path, basename: &str, project_name: &str) -> PathBuf {
    if basename.is_empty() || basename == project_name {
        return relative.to_path_buf();
    }
    let components: Vec<_> = relative.components().collect();
    let Some((file_name, directories)) = components.split_last() else {
        return relative.to_path_buf();
    };
    let mut renamed = PathBuf::new();
    let hyphen_prefix = format!("{basename}-");
    for component in directories {
        let name = component.as_os_str().to_string_lossy();
        let next = if name == basename {
            project_name.to_string()
        } else if let Some(rest) = name.strip_prefix(&hyphen_prefix) {
            format!("{project_name}-{rest}")
        } else {
            name.into_owned()
        };
        renamed.push(next);
    }
    let file_name = file_name.as_os_str().to_string_lossy();
    let path = Path::new(file_name.as_ref() as &str);
    let extension = path
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let has_pretty_parent = relative.parent().is_some_and(|parent| {
        parent
            .components()
            .any(|component| component.as_os_str().to_string_lossy().ends_with(".pretty"))
    });
    let cache_or_rescue = stem.ends_with("-cache") || stem.ends_with("-rescue");
    let library_file = matches!(extension.as_str(), "lib" | "dcm") && !cache_or_rescue;
    if extension == "kicad_wks" || has_pretty_parent || library_file {
        renamed.push(file_name.as_ref() as &str);
        return renamed;
    }
    let stem = stem.replace(basename, project_name);
    let next_name = if extension.is_empty() { stem } else { format!("{stem}.{extension}") };
    renamed.push(next_name);
    renamed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let directory =
            env::temp_dir().join(format!("kaicad-template-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&directory).expect("create temp directory");
        directory
    }

    #[test]
    fn discovery_reads_title_description_and_ignores_invalid_directories() {
        let root = temp_dir();
        let template = root.join("starter");
        fs::create_dir_all(template.join("meta")).expect("create metadata");
        fs::write(
            template.join("meta/info.html"),
            "<html><head><title>  Starter &amp; Board  </title></head><body><p>Hello <b>world</b></p></body></html>",
        )
        .expect("write info");
        fs::create_dir_all(root.join("not-a-template")).expect("create invalid template dir");

        let templates = discover_templates_in(std::slice::from_ref(&root));
        assert_eq!(templates.len(), 1);
        assert_eq!(templates[0].title, "Starter & Board");
        assert_eq!(templates[0].description, "Starter & Board Hello world");
        assert_eq!(templates[0].path, template);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn default_template_is_seeded_with_metadata_and_project() {
        let root = temp_dir();
        let template = ensure_default_template(&root).expect("seed default");
        assert!(template.join("meta/info.html").is_file());
        assert!(template.join("default.kicad_pro").is_file());
        let templates = discover_templates_in(std::slice::from_ref(&root));
        assert_eq!(templates.len(), 1);
        assert_eq!(templates[0].title, "Default");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn creation_renames_basename_files_and_skips_metadata_and_caches() {
        let root = temp_dir();
        let template = root.join("demo");
        fs::create_dir_all(template.join("meta")).expect("meta");
        fs::create_dir_all(template.join("demo-libs")).expect("lib dir");
        fs::write(
            template.join("meta/info.html"),
            "<html><title>Demo</title></html>",
        )
        .expect("info");
        for file in [
            "demo.kicad_pro",
            "demo.kicad_sch",
            "demo.kicad_pcb",
            "demo.kicad_wks",
            "demo-libs/demo.kicad_sym",
            "demo-cache.lib",
            "demo.lib",
            "fp-info-cache",
            "demo.kicad_pro.lock",
            "README.txt",
        ] {
            if let Some(parent) = template.join(file).parent() {
                fs::create_dir_all(parent).expect("file parent");
            }
            fs::write(template.join(file), "fixture").expect("template file");
        }
        let project = root.join("out/my-board.kicad_pro");
        let copied =
            create_project_from_template(&template, &project).expect("create from template");
        assert!(project.is_file());
        assert!(root.join("out/my-board.kicad_sch").is_file());
        assert!(root.join("out/my-board.kicad_pcb").is_file());
        assert!(root.join("out/my-board.kicad_wks").is_file());
        assert!(root.join("out/my-board-libs/my-board.kicad_sym").is_file());
        assert!(root.join("out/my-board-cache.lib").is_file());
        assert!(root.join("out/demo.lib").is_file());
        assert!(root.join("out/README.txt").is_file());
        assert!(!root.join("out/meta").exists());
        assert!(!root.join("out/fp-info-cache").exists());
        assert!(!root.join("out/demo.kicad_pro.lock").exists());
        assert_eq!(copied.len(), 8);

        let second = root.join("second/my-board.kicad_pro");
        fs::create_dir_all(root.join("second")).expect("second dir");
        fs::write(root.join("second/my-board.kicad_sch"), "keep").expect("existing file");
        let error = create_project_from_template(&template, &second)
            .expect_err("existing files are not overwritten");
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            fs::read_to_string(root.join("second/my-board.kicad_sch")).expect("read existing"),
            "keep"
        );
        let _ = fs::remove_dir_all(root);
    }
}
