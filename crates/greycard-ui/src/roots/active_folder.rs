//! Lightweight active-folder safeguard, even outside watched library roots.
//! Directory metadata is read off the Slint/UI thread. Two equal snapshots
//! debounce copies in progress. The existing index/merge/thumbnail paths do
//! the work; the roots watcher remains in place for recursive views.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};
use slint::ComponentHandle;
use crate::{App, Shared};
use super::View;

type Stamp = (u64, Option<SystemTime>);
type Snapshot = BTreeMap<PathBuf, Stamp>;
type Key = (u64, PathBuf);

#[derive(Default)]
pub(crate) struct FolderPoll {
    timer: slint::Timer,
    key: Option<Key>,
    busy: bool,
    settled: Option<Snapshot>,
    candidate: Option<Snapshot>,
}

fn read(dir: &Path) -> std::io::Result<Snapshot> {
    let mut found = Snapshot::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if greycard_core::decode::is_hidden(&path) ||
            !(greycard_core::decode::is_raw_path(&path)
                || greycard_core::picture::is_picture_path(&path)) {
            continue;
        }
        // If something disappears between read_dir and stat, retry the
        // snapshot next tick rather than report a false removal.
        let m = entry.metadata()?;
        if m.is_file() {
            found.insert(path, (m.len(), m.modified().ok()));
        }
    }
    Ok(found)
}

impl FolderPoll {
    fn select(&mut self, key: Option<Key>) {
        if self.key != key {
            self.key = key;
            self.busy = false;
            self.settled = None;
            self.candidate = None;
        }
    }

    /// Two consecutive equal scans. Return paths overwritten in place,
    /// for the no-index fallback; the existing index computes keys and
    /// reports changed_files in the normal case.
    fn observe(&mut self, next: Snapshot) -> Option<Vec<PathBuf>> {
        if self.settled.as_ref() == Some(&next) {
            self.candidate = None;
            return None;
        }
        if self.candidate.as_ref() != Some(&next) {
            self.candidate = Some(next);
            return None;
        }
        let changed = self.settled.as_ref().map_or_else(Vec::new, |old| {
            next.iter().filter_map(|(p, stamp)| {
                old.get(p).filter(|before| *before != stamp).map(|_| p.clone())
            }).collect()
        });
        self.settled = Some(next);
        self.candidate = None;
        Some(changed)
    }
}

pub(crate) fn start(state: &Rc<Shared>, app: &App) {
    let weak = Rc::downgrade(state);
    let app = app.as_weak();
    state.borrow().views.library.active_poll.timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(900),
        move || {
            if let (Some(state), Some(app)) = (weak.upgrade(), app.upgrade()) {
                tick(&state, &app);
            }
        },
    );
}

fn tick(state: &Rc<Shared>, app: &App) {
    let key = {
        let mut st = state.borrow_mut();
        if st.views.library.loading || st.window.batch {
            return;
        }
        // Only the active flat folder. Existing recursive watcher/poll
        // handles library-wide and deep-tree views without another walk.
        let directory = match &st.views.view {
            View::Folder => st.views.library.active_directory.clone(),
            View::Branch { folder, deep: false, .. } => Some(folder.clone()),
            _ => None,
        };
        let key = directory.map(|p| (st.views.view_generation, p));
        let poll = &mut st.views.library.active_poll;
        poll.select(key.clone());
        let Some(key) = key else { return; };
        if poll.busy { return; }
        poll.busy = true;
        key
    };
    let app_weak = app.as_weak();
    let key_out = key.clone();
    let spawned = std::thread::Builder::new()
        .name("greycard active folder".into())
        .spawn(move || {
            let result = read(&key_out.1);
            let _ = slint::invoke_from_event_loop(move || {
                if let (Some(app), Some(state)) = (
                    app_weak.upgrade(),
                    crate::STATE.with(|s| s.borrow().clone()),
                ) {
                    landed(&state, &app, key_out, result);
                }
            });
        });
    if spawned.is_err() {
        let mut st = state.borrow_mut();
        let poll = &mut st.views.library.active_poll;
        if poll.key.as_ref() == Some(&key) { poll.busy = false; }
    }
}

fn landed(state: &Rc<Shared>, app: &App, key: Key, result: std::io::Result<Snapshot>) {
    let (asker, flat, overwritten) = {
        let mut st = state.borrow_mut();
        let current_generation = st.views.view_generation;
        let loading = st.views.library.loading;
        let flat = matches!(st.views.view, View::Folder);
        let poll = &mut st.views.library.active_poll;
        if poll.key.as_ref() != Some(&key) { return; }
        poll.busy = false;
        if current_generation != key.0 || loading { return; }
        let Ok(next) = result else {
            poll.candidate = None;
            return;
        };
        let Some(overwritten) = poll.observe(next) else { return; };
        (st.views.index.as_ref().map(|i| i.asker()), flat, overwritten)
    };
    tracing::debug!("active folder changed: {}", key.1.display());
    if let Some(asker) = &asker {
        asker.changes(vec![greycard_library::Change::Folder(key.1.clone())]);
    }
    if flat {
        // An ordinary folder does not depend on the index to show new
        // files. Merge its disk listing immediately; index results
        // subsequently invalidate changed thumbnail keys.
        if let Some(worker) = crate::WORKER.with(|w| w.borrow().clone()) {
            if asker.is_none() && !overwritten.is_empty() {
                let mut st = state.borrow_mut();
                let files: Vec<_> = overwritten.iter().filter_map(|p| st.file_by_path(p)).collect();
                for file in files {
                    for c in st.cells_of_file(file) {
                        crate::rows::ask_shown(&mut st, &worker, c);
                    }
                }
            }
            super::view::refresh_view(state, app, &worker);
        }
    }
}

#[cfg(test)]
pub(super) fn test_scan(state: &Rc<Shared>, app: &App, directory: &Path) {
    let key = (state.borrow().views.view_generation, directory.to_path_buf());
    state.borrow_mut().views.library.active_poll.select(Some(key.clone()));
    landed(state, app, key, read(directory));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dw5_active_folder_debounces_add_and_overwrite() {
        let mut poll = FolderPoll::default();
        let mut a = Snapshot::new();
        a.insert(PathBuf::from("a.jxl"), (10, None));
        assert!(poll.observe(a.clone()).is_none());
        assert_eq!(poll.observe(a.clone()), Some(Vec::new()));
        assert!(poll.observe(a.clone()).is_none());
        a.insert(PathBuf::from("b.tif"), (20, None));
        assert!(poll.observe(a.clone()).is_none());
        a.insert(PathBuf::from("b.tif"), (30, None));
        assert!(poll.observe(a.clone()).is_none());
        assert_eq!(poll.observe(a.clone()), Some(Vec::new()));
        a.insert(PathBuf::from("a.jxl"), (99, None));
        assert!(poll.observe(a.clone()).is_none());
        assert_eq!(poll.observe(a.clone()), Some(vec![PathBuf::from("a.jxl")]));
        a.remove(Path::new("b.tif"));
        assert!(poll.observe(a.clone()).is_none());
        assert_eq!(poll.observe(a), Some(Vec::new()));
    }
}
