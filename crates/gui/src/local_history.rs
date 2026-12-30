//! Project local history stored as a KiCad-compatible `.history` git repository.
//!
//! KiCad commits project files under `<project>/.history` and restores them
//! from that repository. This module shells out to the `git` command instead of
//! linking libgit2, but keeps the same directory layout, commit messages and
//! save tags so KiCad and KaiCad can read the same history.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const HISTORY_DIR: &str = ".history";

/// One commit shown in the local history pane and restore dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HistorySnapshot {
    pub(crate) hash: String,
    pub(crate) timestamp: i64,
    pub(crate) summary: String,
    pub(crate) message: String,
    pub(crate) files_changed: usize,
    pub(crate) changed_files: Vec<String>,
}

/// Path of the project's history repository.
pub(crate) fn history_dir(project_dir: &Path) -> PathBuf {
    project_dir.join(HISTORY_DIR)
}

/// Whether the project has an initialised local history repository.
pub(crate) fn history_exists(project_dir: &Path) -> bool {
    history_dir(project_dir).join(".git").is_dir()
}

/// Initialise `.history` with KiCad's README and ignore file.
pub(crate) fn init_history(project_dir: &Path) -> io::Result<()> {
    let history = history_dir(project_dir);
    fs::create_dir_all(&history)?;
    if !history.join(".git").is_dir() {
        git_ok(&history, &["init", "-q"])?;
    }
    let ignore = history.join(".gitignore");
    if !ignore.is_file() {
        fs::write(
            &ignore,
            "# KiCad local history exclusions. Edit to add your own rules.\n\
             fp-info-cache\n*-backups/\n",
        )?;
    }
    let readme = history.join("README.txt");
    if !readme.is_file() {
        fs::write(
            &readme,
            "KiCad Local History Directory\n\
             =============================\n\n\
             This directory contains automatic snapshots of your project files.\n\
             KiCad periodically saves copies of your work here, allowing you to\n\
             recover from accidental changes or data loss.\n\n\
             You can browse and restore previous versions through the local history\n\
             pane. The directory can be safely deleted if you no longer need the\n\
             history, but doing so permanently removes all saved snapshots.\n",
        )?;
    }
    Ok(())
}

/// Commit the current project files when they differ from the last snapshot.
///
/// Returns `Ok(None)` when nothing changed.
pub(crate) fn snapshot_project(
    project_dir: &Path,
    title: &str,
) -> io::Result<Option<HistorySnapshot>> {
    if !project_dir.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "project directory does not exist",
        ));
    }
    init_history(project_dir)?;
    let history = history_dir(project_dir);
    let files = collect_project_files(project_dir)?;
    if files.is_empty() {
        return Ok(None);
    }
    let relative_strings = sync_worktree(project_dir, &history, &files)?;

    let tracked = git_ok(&history, &["ls-files"])?;
    if !String::from_utf8_lossy(&tracked).trim().is_empty() {
        git_ok(&history, &["add", "-u", "--", "."])?;
    }
    if !relative_strings.is_empty() {
        let mut arguments: Vec<&str> = vec!["add", "-f", "--"];
        arguments.extend(relative_strings.iter().map(String::as_str));
        git_ok(&history, &arguments)?;
    }
    let staged = git_ok(&history, &["diff", "--cached", "--name-only"])?;
    let changed: Vec<String> = String::from_utf8_lossy(&staged)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    if changed.is_empty() {
        return Ok(None);
    }
    let title = title.trim();
    let title = if title.is_empty() { "Autosave" } else { title };
    let mut message = format!("{title}: {} files changed", changed.len());
    for file in &changed {
        message.push('\n');
        message.push_str(file);
    }
    git_ok(&history, &["commit", "-q", "-m", &message])?;
    let hash =
        String::from_utf8_lossy(&git_ok(&history, &["rev-parse", "HEAD"])?).trim().to_string();
    let timestamp = head_timestamp(&history).unwrap_or_else(|_| unix_seconds());
    Ok(Some(HistorySnapshot {
        hash,
        timestamp,
        summary: title.to_string(),
        message,
        files_changed: changed.len(),
        changed_files: changed,
    }))
}

/// List snapshots, newest first.
pub(crate) fn list_snapshots(project_dir: &Path) -> io::Result<Vec<HistorySnapshot>> {
    if !history_exists(project_dir) {
        return Ok(Vec::new());
    }
    let history = history_dir(project_dir);
    if git(&history, &["rev-parse", "--verify", "HEAD"]).is_err() {
        return Ok(Vec::new());
    }
    let log = git_ok(&history, &["log", "--format=%H%x1f%ct%x1f%B%x1e"])?;
    let text = String::from_utf8_lossy(&log);
    let mut snapshots = Vec::new();
    for record in text.split('\u{1e}') {
        let record = record.trim_start_matches(['\n', '\r']);
        if record.is_empty() {
            continue;
        }
        let mut parts = record.splitn(3, '\u{1f}');
        let Some(hash) = parts.next().map(str::trim).filter(|hash| !hash.is_empty()) else {
            continue;
        };
        let timestamp =
            parts.next().and_then(|value| value.trim().parse::<i64>().ok()).unwrap_or(0);
        let message = parts.next().unwrap_or("").trim_end().to_string();
        let first_line = message.lines().next().unwrap_or("").trim();
        let (summary, files_changed) = split_summary(first_line);
        let changed_files = message
            .lines()
            .skip(1)
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect();
        snapshots.push(HistorySnapshot {
            hash: hash.to_string(),
            timestamp,
            summary,
            message,
            files_changed,
            changed_files,
        });
    }
    Ok(snapshots)
}

fn split_summary(first_line: &str) -> (String, usize) {
    let Some((summary, rest)) = first_line.split_once(':') else {
        return (first_line.to_string(), 0);
    };
    let rest = rest.trim();
    let count = rest
        .strip_suffix("files changed")
        .and_then(|prefix| prefix.trim().parse::<usize>().ok())
        .unwrap_or(0);
    (summary.trim().to_string(), count)
}

/// Read one file from a snapshot without changing the working tree.
pub(crate) fn snapshot_file(
    project_dir: &Path,
    hash: &str,
    relative: &str,
) -> io::Result<Option<Vec<u8>>> {
    if !history_exists(project_dir) {
        return Err(io::Error::new(io::ErrorKind::NotFound, "project has no local history"));
    }
    let history = history_dir(project_dir);
    let full_hash =
        String::from_utf8_lossy(&git_ok(&history, &["rev-parse", &format!("{hash}^{{commit}}")])?)
            .trim()
            .to_string();
    let spec = format!("{full_hash}:{relative}");
    match git(&history, &["show", &spec]) {
        Ok(output) if output.status.success() => Ok(Some(output.stdout)),
        Ok(_) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Restore project files from one snapshot, backing up overwritten files first.
pub(crate) fn restore_snapshot(project_dir: &Path, hash: &str) -> io::Result<Vec<PathBuf>> {
    if !history_exists(project_dir) {
        return Err(io::Error::new(io::ErrorKind::NotFound, "project has no local history"));
    }
    let history = history_dir(project_dir);
    let full_hash =
        String::from_utf8_lossy(&git_ok(&history, &["rev-parse", &format!("{hash}^{{commit}}")])?)
            .trim()
            .to_string();

    // Save the current state so the restore itself can be undone.
    let _ = snapshot_project(project_dir, "Pre-restore backup");

    let listing = git_ok(&history, &["ls-tree", "-r", "--name-only", "-z", &full_hash])?;
    let paths: Vec<String> = String::from_utf8_lossy(&listing)
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect();
    if paths.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "snapshot contains no files"));
    }
    let backup_root = project_dir.join(format!("_restore_backup_{}", unix_seconds()));
    let mut restored = Vec::new();
    for relative in paths {
        if !is_safe_relative(Path::new(&relative)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("snapshot contains unsafe path '{relative}'"),
            ));
        }
        let content = git_ok(&history, &["show", &format!("{full_hash}:{relative}")])?;
        let target = project_dir.join(&relative);
        if target.is_file() {
            let backup = backup_root.join(&relative);
            if let Some(parent) = backup.parent() {
                fs::create_dir_all(parent)?;
            }
            let _ = fs::copy(&target, &backup);
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&target, content)?;
        restored.push(target);
    }
    let _ = snapshot_project(project_dir, &format!("Restored from {}", full_hash));
    let _ = tag_save(project_dir, "project");
    Ok(restored)
}

/// Create KiCad-style `Save_<type>_N` and `Last_Save_<type>` tags at HEAD.
pub(crate) fn tag_save(project_dir: &Path, file_type: &str) -> io::Result<()> {
    if !history_exists(project_dir) {
        return Err(io::Error::new(io::ErrorKind::NotFound, "project has no local history"));
    }
    let history = history_dir(project_dir);
    let file_type = if file_type.trim().is_empty() { "project" } else { file_type.trim() };
    let prefix = format!("Save_{file_type}_");
    let tags = String::from_utf8_lossy(&git_ok(&history, &["tag", "--list"])?).into_owned();
    let mut next = 1usize;
    for tag in tags.lines() {
        if let Some(suffix) = tag.strip_prefix(&prefix) {
            if let Ok(number) = suffix.parse::<usize>() {
                next = next.max(number + 1);
            }
        }
    }
    let save_tag = format!("{prefix}{next}");
    git_ok(&history, &["tag", &save_tag, "HEAD"])?;
    let last_tag = format!("Last_Save_{file_type}");
    git_ok(&history, &["tag", "-f", &last_tag, "HEAD"])?;
    Ok(())
}

/// Whether HEAD is newer than the last explicit save tag.
pub(crate) fn head_newer_than_last_save(project_dir: &Path) -> io::Result<bool> {
    if !history_exists(project_dir) {
        return Ok(false);
    }
    let history = history_dir(project_dir);
    let Ok(head) = head_timestamp(&history) else {
        return Ok(false);
    };
    match git_ok(&history, &["show", "-s", "--format=%ct", "Last_Save_project"]) {
        Ok(value) => {
            let last = String::from_utf8_lossy(&value).trim().parse::<i64>().unwrap_or(0);
            Ok(head > last)
        }
        Err(_) => Ok(true),
    }
}

fn head_timestamp(history: &Path) -> io::Result<i64> {
    let value = git_ok(history, &["show", "-s", "--format=%ct", "HEAD"])?;
    String::from_utf8_lossy(&value)
        .trim()
        .parse::<i64>()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid git commit time"))
}

fn unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn is_safe_relative(path: &Path) -> bool {
    let mut any = false;
    for component in path.components() {
        match component {
            Component::Normal(_) => any = true,
            _ => return false,
        }
    }
    any
}

fn collect_project_files(project_dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    collect_project_files_in(project_dir, project_dir, true, &mut files)?;
    files.sort();
    Ok(files)
}

fn collect_project_files_in(
    project_dir: &Path,
    dir: &Path,
    top_level: bool,
    files: &mut Vec<PathBuf>,
) -> io::Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.filter_map(Result::ok).collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if top_level
            && (name == HISTORY_DIR
                || name == ".git"
                || name == "_restore_backup"
                || name.starts_with("_restore_backup_")
                || name == "_restore_temp"
                || name == "_restore_discard"
                || name.ends_with("-backups"))
        {
            continue;
        }
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            if path.join("project.kicad_pro").is_file() || contains_project_file(&path)? {
                continue;
            }
            collect_project_files_in(project_dir, &path, false, files)?;
        } else if file_type.is_file()
            && name != "fp-info-cache"
            && !name.starts_with('~')
            && !name.ends_with(".lck")
            && is_kicad_project_file(&name)
        {
            if let Ok(relative) = path.strip_prefix(project_dir) {
                files.push(relative.to_path_buf());
            }
        }
    }
    Ok(())
}

fn contains_project_file(dir: &Path) -> io::Result<bool> {
    for entry in fs::read_dir(dir)?.filter_map(Result::ok) {
        if entry.file_type()?.is_file()
            && entry.file_name().to_string_lossy().to_ascii_lowercase().ends_with(".kicad_pro")
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn is_kicad_project_file(name: &str) -> bool {
    if name == "sym-lib-table" || name == "fp-lib-table" {
        return true;
    }
    Path::new(name)
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase().starts_with("kicad_"))
        .unwrap_or(false)
}

fn sync_worktree(project_dir: &Path, history: &Path, files: &[PathBuf]) -> io::Result<Vec<String>> {
    clear_history_worktree(history)?;
    let mut relative_strings = Vec::with_capacity(files.len());
    for relative in files {
        let source = project_dir.join(relative);
        let destination = history.join(relative);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&source, &destination)?;
        relative_strings.push(
            relative
                .components()
                .map(|component| component.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/"),
        );
    }
    Ok(relative_strings)
}

fn clear_history_worktree(history: &Path) -> io::Result<()> {
    for entry in fs::read_dir(history)?.filter_map(Result::ok) {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if matches!(name.as_ref(), ".git" | ".gitignore" | "README.txt") {
            continue;
        }
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(&path)?;
        } else {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

fn git(repo: &Path, args: &[&str]) -> io::Result<std::process::Output> {
    Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "-c",
            "user.name=KaiCad",
            "-c",
            "user.email=noreply@kicad.org",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
}

fn git_ok(repo: &Path, args: &[&str]) -> io::Result<Vec<u8>> {
    let output = git(repo, args)?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_available() -> bool {
        Command::new("git")
            .arg("--version")
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }

    fn temp_project() -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("kaicad-history-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&directory).expect("create temp project");
        fs::write(
            directory.join("demo.kicad_pro"),
            "{\"meta\":{\"filename\":\"demo.kicad_pro\",\"version\":1}}\n",
        )
        .expect("write project");
        fs::write(directory.join("demo.kicad_sch"), "(kicad_sch)\n").expect("write schematic");
        directory
    }

    #[test]
    fn snapshots_are_deduplicated_listed_and_tagged() {
        if !git_available() {
            return;
        }
        let project = temp_project();
        assert!(!history_exists(&project));
        let first = snapshot_project(&project, "Autosave")
            .expect("snapshot")
            .expect("first snapshot commits");
        assert!(history_exists(&project));
        assert_eq!(first.summary, "Autosave");
        assert_eq!(first.files_changed, 2);
        assert!(snapshot_project(&project, "Autosave").expect("no-op").is_none());

        fs::write(project.join("demo.kicad_sch"), "(kicad_sch (version 20231120))\n")
            .expect("modify schematic");
        let second = snapshot_project(&project, "Save schematic")
            .expect("snapshot")
            .expect("second snapshot commits");
        assert_eq!(second.summary, "Save schematic");
        assert_eq!(second.files_changed, 1);

        let snapshots = list_snapshots(&project).expect("list snapshots");
        assert_eq!(snapshots.len(), 2);
        assert_eq!(snapshots[0].hash, second.hash);
        assert_eq!(snapshots[1].hash, first.hash);

        tag_save(&project, "project").expect("tag save");
        assert!(!head_newer_than_last_save(&project).expect("compare head to tag"));
        let tags = git_ok(&history_dir(&project), &["tag", "--list"]).expect("list tags");
        let tags = String::from_utf8_lossy(&tags);
        assert!(tags.contains("Save_project_1"));
        assert!(tags.contains("Last_Save_project"));
        let _ = fs::remove_dir_all(project);
    }

    #[test]
    fn restore_overlays_files_backs_up_overwrites_and_records_a_snapshot() {
        if !git_available() {
            return;
        }
        let project = temp_project();
        let first =
            snapshot_project(&project, "Autosave").expect("snapshot").expect("first snapshot");
        fs::write(project.join("demo.kicad_sch"), "(kicad_sch changed)\n").expect("modify");
        fs::write(project.join("notes.txt"), "not part of history\n").expect("write notes");
        snapshot_project(&project, "Save schematic").expect("snapshot").expect("second snapshot");

        let restored = restore_snapshot(&project, &first.hash).expect("restore");
        assert_eq!(restored.len(), 2);
        assert_eq!(
            fs::read_to_string(project.join("demo.kicad_sch")).expect("read schematic"),
            "(kicad_sch)\n"
        );
        assert_eq!(
            fs::read_to_string(project.join("notes.txt")).expect("notes untouched"),
            "not part of history\n"
        );
        let backups: Vec<_> = fs::read_dir(&project)
            .expect("read project")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("_restore_backup_"))
            .collect();
        assert_eq!(backups.len(), 1);
        let snapshots = list_snapshots(&project).expect("list");
        assert!(snapshots[0].summary.starts_with("Restored from"));
        let _ = fs::remove_dir_all(project);
    }

    #[test]
    fn history_ignores_non_project_files_histories_and_backup_folders() {
        if !git_available() {
            return;
        }
        let project = temp_project();
        fs::write(project.join("notes.txt"), "private\n").expect("notes");
        fs::create_dir_all(project.join("demo-backups")).expect("backup dir");
        fs::write(project.join("demo-backups/old.kicad_sch"), "old\n").expect("backup file");
        fs::create_dir_all(project.join("nested")).expect("nested dir");
        fs::write(project.join("nested/nested.kicad_pro"), "{}\n").expect("nested project");
        fs::write(project.join("nested/nested.kicad_sch"), "(kicad_sch)\n").expect("nested sch");
        snapshot_project(&project, "Autosave").expect("snapshot").expect("commit");
        let list = git_ok(&history_dir(&project), &["ls-files"]).expect("list");
        let tracked = String::from_utf8_lossy(&list);
        assert!(tracked.contains("demo.kicad_pro"));
        assert!(tracked.contains("demo.kicad_sch"));
        assert!(!tracked.contains("notes.txt"));
        assert!(!tracked.contains("old.kicad_sch"));
        assert!(!tracked.contains("nested"));
        assert!(!tracked.contains(".history"));
        let _ = fs::remove_dir_all(project);
    }
}
