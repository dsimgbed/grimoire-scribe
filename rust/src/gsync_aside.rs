//! Files the core set aside (`<file>.damaged-<time>`, `store_load_page`).
//!
//! A file that is missing for that reason was not deleted by anyone, so sync restores it from
//! Drive; and what the core may since have saved in its place (a blank page with new ink) must
//! not replace the Drive copy. An aside is *answered* once its file is back and in step with the
//! sync base; from then on the file is treated like any other (it can be deleted again).
//! Answered asides are kept in `<state_dir>/asides.txt`. The `.damaged-*` files themselves are
//! out of sync scope: they are only read (to compare them with the Drive copy), never written,
//! moved or removed here.
//!
//! Three limits on restoring:
//! - A page no longer in `notebook.ini`'s `pages=` was deleted by the user (the core's own
//!   recovery rule, `store_recover_pages`): that is an ordinary delete.
//! - A Drive copy with the bytes of an aside would only be set aside again: it is left on Drive,
//!   and what is written here in its place is uploaded over it (the aside keeps those bytes).
//! - A blank page over an aside holds nothing, so the Drive copy simply replaces it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::gsync_page::{raw_parse, RawChunk};
use crate::gsync_run::{md5_of_file, page_id_of, parse_ini_pages};
use crate::gsync_state::{Action, RemoteFile, SyncState};
use crate::md5::md5_of;
use crate::util::qlog_str;

const MARK: &str = ".damaged-";
const ANSWERED_FILE: &str = "asides.txt";

#[derive(Debug, Default)]
pub struct Asides {
    /// Original relative path -> the relative paths of its set-aside copies.
    found: BTreeMap<String, Vec<String>>,
    answered: BTreeSet<String>,
    saved: BTreeSet<String>,
    path: PathBuf,
    root: PathBuf,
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
            root: root.to_path_buf(),
        }
    }

    fn unanswered(&self, rel: &str) -> bool {
        self.found
            .get(rel)
            .is_some_and(|asides| asides.iter().any(|a| !self.answered.contains(a)))
    }

    /// A page that `notebook.ini` no longer lists: the user deleted it, or the list was rebuilt
    /// without it. Either way the core never brings it back. A `notebook.ini` that is missing,
    /// unreadable or without a page list says nothing (the core would rebuild the list).
    fn page_deleted(&self, rel: &str) -> bool {
        let Some((nb_id, pid)) = page_id_of(rel) else {
            return false;
        };
        let ini = self.root.join("notebooks").join(nb_id).join("notebook.ini");
        let Ok(ini) = fs::read(ini) else {
            return false;
        };
        let pages = parse_ini_pages(&String::from_utf8_lossy(&ini));
        !pages.is_empty() && !pages.contains(&pid)
    }

    /// A page file here with no strokes and no data this version does not know.
    fn blank_page(&self, rel: &str) -> bool {
        page_id_of(rel).is_some()
            && fs::read(self.root.join(rel)).is_ok_and(|bytes| {
                raw_parse(&bytes).is_some_and(|p| {
                    p.strokes.is_empty()
                        && !p.trailing_garbage
                        && !p.chunks.iter().any(RawChunk::critical)
                })
            })
    }

    fn same_as_an_aside(&self, rel: &str, md5: &str) -> bool {
        self.found.get(rel).is_some_and(|asides| {
            asides.iter().any(|a| {
                let abs = self.root.join(a);
                fs::symlink_metadata(&abs).is_ok_and(|m| m.file_type().is_file())
                    && md5_of_file(&abs).is_ok_and(|x| x.eq_ignore_ascii_case(md5))
            })
        })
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
    /// - missing here: `TrashRemote` becomes `Download`, unless the page was deleted;
    /// - a blank page in its place: `Download`;
    /// - a different file in its place while Drive holds the very bytes set aside: `Upload`;
    /// - a different file in its place otherwise: merged without a page base, so a page becomes a
    ///   conflict copy and both versions are kept;
    /// - any `Download` of the very bytes set aside becomes `Noop`.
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
            let rf = remote.get(rel);
            match *action {
                Action::TrashRemote if self.page_deleted(rel) => continue,
                Action::TrashRemote | Action::Download => {}
                Action::Upload | Action::Merge if rf.is_some() => {
                    if !self.blank_page(rel) {
                        if rf.is_some_and(|r| self.same_as_an_aside(rel, &r.md5)) {
                            *action = Action::Upload;
                        } else if let Some(base) = state.files.get_mut(rel) {
                            base.page = None;
                            *action = Action::Merge;
                        }
                        continue;
                    }
                }
                _ => continue,
            }
            *action = if rf.is_some_and(|r| self.same_as_an_aside(rel, &r.md5)) {
                qlog_str(&format!(
                    "gsync: {rel} on Drive is the copy that was set aside; not restoring it"
                ));
                Action::Noop
            } else {
                Action::Download
            };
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
