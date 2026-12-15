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

    /// Two consecutive equal scans. Return the paths overwritten in place.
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

fn directory(st: &crate::State) -> Option<&Path> {
    match &st.views.view {
        View::Folder => super::view::flat_folder(st),
        View::Branch { folder, deep: false, .. } => Some(folder),
        _ => None,
    }
}

fn tick(state: &Rc<Shared>, app: &App) {
    let key = {
        let mut st = state.borrow_mut();
        if st.views.library.loading || st.window.batch {
            return;
        }
        // Only the active flat folder. Existing recursive watcher/poll
        // handles library-wide and deep-tree views without another walk.
        let key = directory(&st).map(|path| (st.views.view_generation, path.to_path_buf()));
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
        let still_here = st.views.view_generation == key.0
            && directory(&st) == Some(key.1.as_path());
        let loading = st.views.library.loading;
        let flat = matches!(st.views.view, View::Folder);
        let poll = &mut st.views.library.active_poll;
        if poll.key.as_ref() != Some(&key) { return; }
        poll.busy = false;
        if !still_here || loading { return; }
        let Ok(next) = result else {
            poll.candidate = None;
            return;
        };
        let Some(overwritten) = poll.observe(next) else { return; };
        if flat {
            st.views.library.active_directory.get_or_insert_with(|| key.1.clone());
        }
        (st.views.index.as_ref().map(|i| i.asker()), flat, overwritten)
    };
    tracing::debug!("active folder changed: {}", key.1.display());
    if let Some(asker) = &asker {
        asker.changes(vec![greycard_library::Change::Folder(key.1.clone())]);
    }
    if flat {
        // An ordinary folder does not depend on the index to show new
        // files. Merge its disk listing and refresh changed tiles
        // even when an index exists but this folder is outside its roots.
        if let Some(worker) = crate::WORKER.with(|w| w.borrow().clone()) {
            if !overwritten.is_empty() {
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
pub(super) fn test_scan(state: &Rc<Shared>, app: &App, expected: &Path) {
    let key = {
        let st = state.borrow();
        let path = directory(&st).expect("a folder whose open view is refreshed");
        assert_eq!(path, expected);
        (st.views.view_generation, path.to_path_buf())
    };
    state.borrow_mut().views.library.active_poll.select(Some(key.clone()));
    let result = read(&key.1);
    landed(state, app, key, result);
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
