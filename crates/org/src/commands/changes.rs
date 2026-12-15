// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Snapshot checks and ordered file replacement for staged Org mutations.

use std::path::{Path, PathBuf};

use org_tools_core::files::{write_bytes_atomic, write_file_atomic};
use org_tools_core::source::SourceFile;

/// Holds a proposed replacement and the original text that produced it.
pub(crate) struct StagedChange {
    /// Identifies the file being replaced.
    pub(crate) path: PathBuf,
    /// Stores the original text, or no value for a new file.
    pub(crate) original: Option<String>,
    /// Holds the complete proposed text.
    pub(crate) content: String,
}

/// Reads an existing destination, distinguishing a new file from a read failure.
pub(crate) fn snapshot(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && !path.is_symlink() => {
            Ok(None)
        }
        Err(error) => Err(format!("error reading {}: {error}", path.display())),
    }
}

/// Checks the source snapshot before committing a single-file mutation.
pub(crate) fn commit_edit(source: &SourceFile, content: &str) -> Result<(), String> {
    let change = StagedChange::from_source(source, content)?;
    write_file_atomic(&change.path, &change.content)
        .map_err(|error| format!("error writing {}: {error}", change.path.display()))
}

impl StagedChange {
    /// Retains the raw original for rollback after checking the normalized source text.
    pub(crate) fn from_source(source: &SourceFile, content: &str) -> Result<Self, String> {
        let path = &source.path;
        let original = std::fs::read_to_string(path)
            .map_err(|error| format!("error reading {}: {error}", path.display()))?;
        if original != source.content
            && SourceFile::new(path, original.clone()).content != source.content
        {
            return Err(format!("file changed while planning: {}", path.display()));
        }
        Ok(Self {
            path: path.clone(),
            original: Some(original),
            content: content.to_owned(),
        })
    }

    /// Rejects a stale plan before it can overwrite a concurrent change.
    fn validate(&self) -> Result<(), String> {
        if snapshot(&self.path)? != self.original {
            return Err(format!(
                "file changed while planning: {}",
                self.path.display()
            ));
        }
        Ok(())
    }

    /// Restores a previous file only if the staged version is still present.
    fn restore(&self) -> Result<(), String> {
        if snapshot(&self.path)?.as_ref() != Some(&self.content) {
            return Err(format!(
                "cannot restore changed file {}",
                self.path.display()
            ));
        }
        match &self.original {
            Some(original) => write_bytes_atomic(&self.path, original.as_bytes()),
            None => std::fs::remove_file(&self.path),
        }
        .map_err(|error| format!("error restoring {}: {error}", self.path.display()))
    }

    /// Rechecks the original immediately before the atomic replacement.
    fn write(&self) -> Result<(), String> {
        self.validate()?;
        write_file_atomic(&self.path, &self.content)
            .map_err(|error| format!("error writing {}: {error}", self.path.display()))
    }
}

/// Commits destination-first edits and restores earlier writes in reverse order on failure.
pub(crate) fn commit_changes(changes: &[StagedChange]) -> Result<Vec<PathBuf>, String> {
    for change in changes {
        change.validate()?;
    }
    for (index, change) in changes.iter().enumerate() {
        if let Err(error) = change.write() {
            for written in changes[..index].iter().rev() {
                written
                    .restore()
                    .map_err(|restore| format!("{error}. Rollback stopped: {restore}"))?;
            }
            return Err(error);
        }
    }
    Ok(changes.iter().map(|change| change.path.clone()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rejects stale snapshots without touching the first file or overwriting external edits.
    #[test]
    fn concurrent_change_rejects_batch() {
        let dir = tempfile::tempdir().unwrap();
        let changes = ["first", "second"].map(|name| StagedChange {
            path: dir.path().join(name),
            content: "mine".into(),
            original: None,
        });
        std::fs::write(&changes[1].path, "other").unwrap();
        assert!(commit_changes(&changes).is_err());
        assert!(!changes[0].path.exists());
        assert_eq!(std::fs::read_to_string(&changes[1].path).unwrap(), "other");
    }

    /// Restores original line endings and removes newly created files after a late write error.
    #[test]
    fn rollback_restores_exact_disk_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let original = "* Café\r\nBody\r\n";
        let first = dir.path().join("first.org");
        std::fs::write(&first, original).unwrap();
        let changes = ["first.org", "new/second.org", "new"].map(|name| StagedChange {
            path: dir.path().join(name),
            original: (name == "first.org").then(|| original.to_owned()),
            content: "* Replacement\n".into(),
        });
        assert!(commit_changes(&changes).is_err());
        assert_eq!(std::fs::read_to_string(first).unwrap(), original);
        assert!(!changes[1].path.exists());
    }
}
