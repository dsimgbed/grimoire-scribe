//! Files the core set aside (`<file>.damaged-<time>`, `store_load_page`).
//!
//! A file that is missing for that reason was not deleted by anyone, so sync restores it from
//! Drive; and what the core may since have saved in its place (a blank page with new ink) must
//! not replace the Drive copy. An aside is *answered* once its file is back and in step with the
//! sync base; from then on the file is treated like any other (it can be deleted again).
//! Answered asides are kept in `<state_dir>/asides.txt`. The `.damaged-*` files themselves are
//! out of sync scope and are never read, moved or removed here.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::gsync_state::{Action, RemoteFile, SyncState};
use crate::md5::md5_of;

const MARK: &str = ".damaged-";
const ANSWERED_FILE: &str = "asides.txt";

#[derive(Debug, Default)]
pub struct Asides {
    /// Original relative path -> the relative paths of its set-aside copies.
    found: BTreeMap<String, Vec<String>>,
    answered: BTreeSet<String>,
    saved: BTreeSet<String>,
    path: PathBuf,
}

fn walk(dir: &Path, prefix: &str, out: &mut BTreeMap<String, Vec<String>>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let (Some(name), Ok(ft)) = (name.to_str(), entry.file_type()) else {
            continue;
        };
        if let Some((original, _)) = name.split_once(MARK) {
            if !original.is_empty() {
                out.entry(format!("{prefix}{original}"))
                    .or_default()
                    .push(format!("{prefix}{name}"));
            }
        } else if ft.is_dir() && !name.starts_with('.') {
            walk(&entry.path(), &format!("{prefix}{name}/"), out);
        }
    }
}

impl Asides {
    /// Finds every set-aside file under `root` and loads the answered ones from `state_dir`.
    pub fn load(root: &Path, state_dir: &Path) -> Asides {
        let mut found = BTreeMap::new();
        // Only what sync covers: the two root files and the notebook folders.
        if let Ok(entries) = fs::read_dir(root) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(name) = name.to_str() else {
                    continue;
                };
                if let Some((original, _)) = name.split_once(MARK) {
                    found
                        .entry(original.to_string())
                        .or_insert_with(Vec::new)
                        .push(name.to_string());
                }
            }
        }
        walk(&root.join("notebooks"), "notebooks/", &mut found);
        let path = state_dir.join(ANSWERED_FILE);
        let saved: BTreeSet<String> = fs::read_to_string(&path)
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect();
        Asides {
            found,
            answered: saved.clone(),
            saved,
            path,
        }
    }

    fn unanswered(&self, rel: &str) -> bool {
        self.found
            .get(rel)
            .is_some_and(|asides| asides.iter().any(|a| !self.answered.contains(a)))
    }

    /// Marks asides whose file is present and equals its sync base as answered.
    pub fn answer_settled(&mut self, root: &Path, state: &SyncState) {
        let settled: Vec<String> = self
            .found
            .keys()
            .filter(|rel| self.unanswered(rel))
            .filter(|rel| {
                state.files.get(*rel).is_some_and(|base| {
                    fs::read(root.join(rel))
                        .is_ok_and(|bytes| md5_of(&bytes).eq_ignore_ascii_case(&base.md5))
                })
            })
            .cloned()
            .collect();
        for rel in settled {
            self.answered.extend(self.found[&rel].iter().cloned());
        }
    }

    /// Adjusts `plan()`'s actions for files with an unanswered aside:
    /// - missing here: `TrashRemote` becomes `Download`;
    /// - a different file in its place: merged without a page base, so a page becomes a
    ///   conflict copy and both versions are kept.
    pub fn apply(
        &self,
        actions: &mut [(String, Action)],
        state: &mut SyncState,
        remote: &BTreeMap<String, RemoteFile>,
    ) {
        for (rel, action) in actions {
            if !self.unanswered(rel) {
                continue;
            }
            match *action {
                Action::TrashRemote => *action = Action::Download,
                Action::Upload | Action::Merge if remote.contains_key(rel) => {
                    if let Some(base) = state.files.get_mut(rel) {
                        base.page = None;
                        *action = Action::Merge;
                    }
                }
                _ => {}
            }
        }
    }

    /// Writes the answered list atomically when it changed (entries whose aside is gone are dropped).
    pub fn save(&mut self) -> io::Result<()> {
        let present: BTreeSet<&String> = self.found.values().flatten().collect();
        self.answered.retain(|a| present.contains(a));
        if self.answered == self.saved {
            return Ok(());
        }
        let Some(dir) = self.path.parent() else {
            return Ok(());
        };
        fs::create_dir_all(dir)?;
        let tmp = dir.join(format!("{ANSWERED_FILE}.tmp"));
        {
            let mut f = fs::File::create(&tmp)?;
            for a in &self.answered {
                writeln!(f, "{a}")?;
            }
            f.sync_all()?;
        }
        fs::rename(&tmp, &self.path)?;
        self.saved = self.answered.clone();
        Ok(())
    }
}
