//! Zephyr Sorter inspects a folder and can tidy it, from a browser window or the terminal.
//!
//! The job is "Log Scanner" (Parse files for ERROR and WARN lines) and results are handled
//! by "Snapshot Poller" (Compare directory state between ticks). Nothing on disk changes
//! unless [`Options::apply`] is set.

#[cfg(not(target_os = "windows"))]
compile_error!("Zephyr Sorter supports Windows only.");

pub mod app;
pub mod gui;

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Findings listed in a report before the rest is only counted.
pub const NOTES_LIMIT: usize = 14;
/// Longest file name stem produced when renaming.
pub const NAME_MAX: usize = 51;
/// How often the folder is polled for changes after applying.
pub const POLL_TICKS: usize = 2;

/// One planned or reported step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Move a file to another folder.
    Move {
        /// Current location.
        from: PathBuf,
        /// New location.
        to: PathBuf,
    },
    /// Rename a file inside its folder.
    Rename {
        /// Current location.
        from: PathBuf,
        /// New location.
        to: PathBuf,
    },
    /// A finding that needs no file change.
    Note(String),
}

/// Settings of one run.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Carry out the planned file changes instead of only reporting them.
    pub apply: bool,
    /// Text put in front of renamed files.
    pub prefix: String,
}

/// What a run found and did.
#[derive(Debug, Clone, Default)]
pub struct Report {
    /// Files looked at.
    pub scanned: usize,
    /// Planned steps and findings.
    pub actions: Vec<Action>,
    /// Named counters, for example per category.
    pub counts: BTreeMap<String, u64>,
    /// File changes that were carried out.
    pub applied: usize,
    /// Differences seen in the folder while polling.
    pub changes: Vec<String>,
}

impl Report {
    fn count(&mut self, key: &str, by: u64) {
        *self.counts.entry(key.to_owned()).or_insert(0) += by;
    }
}

/// Regular files directly inside `dir`, sorted by name.
fn files_in(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            files.push(entry.path());
        }
    }
    files.sort();
    Ok(files)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// One line of text for a step.
pub fn format_action(action: &Action) -> String {
    match action {
        Action::Move { from, to } => format!("move {} -> {}", file_name(from), to.display()),
        Action::Rename { from, to } => format!("rename {} -> {}", file_name(from), file_name(to)),
        Action::Note(text) => format!("note {text}"),
    }
}

/// Carry out every move and rename in the report.
fn apply_actions(report: &mut Report) -> io::Result<()> {
    for action in &report.actions {
        let (from, to) = match action {
            Action::Move { from, to } | Action::Rename { from, to } => (from, to),
            Action::Note(_) => continue,
        };
        if to.exists() && !same_file_name_ignoring_case(from, to) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} already exists", to.display()),
            ));
        }
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(from, to)?;
        report.applied += 1;
    }
    Ok(())
}

fn same_file_name_ignoring_case(a: &Path, b: &Path) -> bool {
    a.parent() == b.parent() && file_name(a).eq_ignore_ascii_case(&file_name(b))
}

/// Analyse `root` and, when `options.apply` is set, carry out the result.
pub fn run(root: &Path, options: &Options) -> io::Result<Report> {
    let mut report = analyze(root, options)?;
    execute(root, &mut report, options)?;
    Ok(report)
}

/// What this tool does, shown in the output header.
pub const TASK: &str = "count errors and warnings in log files";

fn is_log_file(path: &Path) -> bool {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .is_some_and(|e| e == "log" || e == "txt")
}

/// Read every `.log` and `.txt` file and count lines containing `ERROR` or `WARN`.
/// The first findings are listed as notes; the rest are only counted. No file changes.
fn analyze(root: &Path, _options: &Options) -> io::Result<Report> {
    let mut report = Report::default();
    for path in files_in(root)?.into_iter().filter(|p| is_log_file(p)) {
        report.scanned += 1;
        let text = String::from_utf8_lossy(&fs::read(&path)?).into_owned();
        for (number, line) in text.lines().enumerate() {
            let level = if line.contains("ERROR") {
                "errors"
            } else if line.contains("WARN") {
                "warnings"
            } else {
                continue;
            };
            report.count(level, 1);
            if report.actions.len() < NOTES_LIMIT {
                report.actions.push(Action::Note(format!(
                    "{}:{}: {}",
                    file_name(&path),
                    number + 1,
                    line.trim()
                )));
            }
        }
    }
    Ok(report)
}

/// How results are handled, shown in the output header.
pub const MODE: &str =
    "snapshots: compares the folder before and after, changes files only with --apply";

/// File name and size of every file directly inside `root`.
fn snapshot(root: &Path) -> io::Result<BTreeMap<String, u64>> {
    let mut state = BTreeMap::new();
    for path in files_in(root)? {
        state.insert(file_name(&path), fs::metadata(&path)?.len());
    }
    Ok(state)
}

fn differences(before: &BTreeMap<String, u64>, after: &BTreeMap<String, u64>) -> Vec<String> {
    let mut changes = Vec::new();
    for (name, size) in after {
        match before.get(name) {
            None => changes.push(format!("+ {name}")),
            Some(old) if old != size => changes.push(format!("~ {name}")),
            Some(_) => {}
        }
    }
    for name in before.keys().filter(|name| !after.contains_key(*name)) {
        changes.push(format!("- {name}"));
    }
    changes
}

/// Take a snapshot, apply if requested, then poll until the folder stops changing
/// (at most a few ticks) and record what differs from the first snapshot.
fn execute(root: &Path, report: &mut Report, options: &Options) -> io::Result<()> {
    let start = snapshot(root)?;
    if options.apply {
        apply_actions(report)?;
    }
    let mut latest = snapshot(root)?;
    for _ in 0..POLL_TICKS {
        std::thread::sleep(std::time::Duration::from_millis(20));
        let current = snapshot(root)?;
        if current == latest {
            break;
        }
        latest = current;
    }
    report.changes = differences(&start, &latest);
    Ok(())
}

/// A readable summary including the changes seen between snapshots.
pub fn render(report: &Report) -> String {
    let mut out = format!("scanned {} file(s)\n", report.scanned);
    for (key, value) in &report.counts {
        out.push_str(&format!("  {key}: {value}\n"));
    }
    for action in &report.actions {
        out.push_str(&format!("  {}\n", format_action(action)));
    }
    if report.changes.is_empty() {
        out.push_str("no changes between snapshots\n");
    } else {
        out.push_str("changes between snapshots:\n");
        for change in &report.changes {
            out.push_str(&format!("  {change}\n"));
        }
    }
    out
}

/// Write a few sample files into `dir` so the tool can be tried safely.
pub fn create_samples(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    fs::write(dir.join("Holiday Photo.PNG"), b"png")?;
    fs::write(dir.join("notes.txt"), "remember WARN levels\n")?;
    fs::write(dir.join("Report Final.PDF"), b"pdf")?;
    fs::write(
        dir.join("server.log"),
        "INFO started\nERROR disk full\nWARN slow response\n",
    )?;
    fs::write(dir.join("main.rs"), "fn main() {}\n")?;
    Ok(())
}

/// Run on sample files inside `dir` and check the outcome; used by `--smoke`.
pub fn smoke(dir: &Path) -> io::Result<String> {
    let samples = dir.join("samples");
    create_samples(&samples)?;
    let options = Options {
        apply: true,
        prefix: "demo".into(),
    };
    let report = run(&samples, &options)?;
    if report.scanned == 0 || report.actions.is_empty() {
        return Err(io::Error::other("self check found nothing to do"));
    }
    Ok(format!(
        "scanned={} actions={} applied={}",
        report.scanned,
        report.actions.len(),
        report.applied
    ))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("zephyr-sorter-{name}-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).expect("scratch folder");
        dir
    }

    fn listing(dir: &Path) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        let mut pending = vec![dir.to_path_buf()];
        while let Some(current) = pending.pop() {
            for entry in fs::read_dir(&current).expect("readable") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    names.insert(
                        path.strip_prefix(dir)
                            .expect("inside")
                            .display()
                            .to_string(),
                    );
                }
            }
        }
        names
    }

    #[test]
    fn preview_never_touches_the_folder() {
        let dir = scratch("preview");
        create_samples(&dir).expect("samples");
        let before = listing(&dir);
        let report = run(&dir, &Options::default()).expect("runs");
        assert_eq!(listing(&dir), before);
        assert_eq!(report.applied, 0);
        assert!(report.scanned > 0);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn applying_twice_is_safe() {
        let dir = scratch("twice");
        create_samples(&dir).expect("samples");
        let options = Options {
            apply: true,
            prefix: "demo".into(),
        };
        run(&dir, &options).expect("first run");
        run(&dir, &options).expect("second run");
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn empty_folders_give_empty_reports() {
        let dir = scratch("empty");
        let report = run(&dir, &Options::default()).expect("runs");
        assert_eq!(report.scanned, 0);
        assert!(report.actions.is_empty());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn missing_folders_are_errors() {
        assert!(run(Path::new("/definitely/not/here"), &Options::default()).is_err());
    }

    #[test]
    fn rendering_mentions_every_counter() {
        let dir = scratch("render");
        create_samples(&dir).expect("samples");
        let report = run(&dir, &Options::default()).expect("runs");
        let text = render(&report);
        for key in report.counts.keys() {
            assert!(text.contains(key.as_str()), "{key} missing from report");
        }
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn smoke_check_passes() {
        let dir = scratch("smoke");
        assert!(smoke(&dir).is_ok());
        fs::remove_dir_all(dir).ok();
    }
}
