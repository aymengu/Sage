//! The "Open Recent" list: the scene files that were last saved or opened, newest first.
//!
//! Headless on purpose (no gpui, no disk access here): the app keeps it in `recent.json` next to
//! `clipboard.json` and shows it in the File menu. Same path twice is one entry that moves to the
//! front; the list never holds more than [`RECENT_MAX`] entries.

use std::path::{Path, PathBuf};

/// Most entries kept.
pub const RECENT_MAX: usize = 10;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecentFiles {
    paths: Vec<PathBuf>,
}

impl RecentFiles {
    pub fn new() -> Self {
        Self::default()
    }

    /// `path` becomes the newest entry (an older entry for the same path is dropped); the oldest fall off past [`RECENT_MAX`].
    pub fn push(&mut self, path: &Path) {
        self.paths.retain(|p| p != path);
        self.paths.insert(0, path.to_path_buf());
        self.paths.truncate(RECENT_MAX);
    }

    /// Forgets `path` (for example because the file is gone). Returns whether it was in the list.
    pub fn remove(&mut self, path: &Path) -> bool {
        let n = self.paths.len();
        self.paths.retain(|p| p != path);
        self.paths.len() != n
    }

    /// Newest first.
    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    pub fn get(&self, i: usize) -> Option<&PathBuf> {
        self.paths.get(i)
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    pub fn len(&self) -> usize {
        self.paths.len()
    }

    /// A JSON array of path strings, newest first. A path that is not valid Unicode cannot be written and is skipped.
    pub fn to_json(&self) -> String {
        let list: Vec<&str> = self.paths.iter().filter_map(|p| p.to_str()).collect();
        serde_json::to_string_pretty(&list).unwrap_or_else(|_| "[]".into())
    }

    /// Reads what `to_json` wrote. Anything unreadable gives an empty list, entries that are not strings or are empty are
    /// skipped, repeats keep their first (newest) place, and the list is cut to [`RECENT_MAX`]: a damaged file never stops the app.
    pub fn from_json(text: &str) -> Self {
        let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(text) else { return Self::default() };
        let mut paths: Vec<PathBuf> = vec![];
        for s in items.iter().filter_map(|v| v.as_str()).filter(|s| !s.is_empty()) {
            let p = PathBuf::from(s);
            if !paths.contains(&p) {
                paths.push(p);
            }
        }
        paths.truncate(RECENT_MAX);
        RecentFiles { paths }
    }
}
