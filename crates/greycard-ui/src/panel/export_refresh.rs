//! Refresh the filmstrip after a successful export, without depending
//! on a filesystem watcher (which may not cover the output folder).

use std::path::Path;
use std::rc::Rc;

#[cfg(not(test))]
use slint::ComponentHandle;

use crate::{App, Shared};

pub(crate) fn written(state: &Rc<Shared>, app: &App, source: &Path, path: &Path) {
    let Some(worker) = crate::WORKER.with(|w| w.borrow().clone()) else {
        return;
    };
    let old = {
        let mut st = state.borrow_mut();
        // The source's tile may still have the picture from before
        // the edit/export. Every version asks for its own saved look.
        if let Some(file) = st.file_by_path(source) {
            for c in st.cells_of_file(file) {
                crate::rows::ask_shown(&mut st, &worker, c);
            }
        }
        // Ask for the output directory explicitly: a new JXL should
        // appear in an open folder even without an OS watcher event.
        if let (Some(indexer), Some(parent)) = (&st.views.index, path.parent()) {
            indexer
                .asker()
                .changes(vec![greycard_library::Change::Folder(parent.to_path_buf())]);
        }
        let Some(file) = st.file_by_path(path) else {
            return;
        };
        st.from_row.get(file).and_then(|r| r.key.clone())
    };
    let path = path.to_path_buf();
    // Hash only the small head needed by the cache, off the UI thread.
    // The full JXL is decoded later by the existing thumbnail pool.
    #[cfg(test)]
    {
        let new = crate::worker::thumb_key(&path);
        refreshed(state, app, &path, old.as_ref(), new.as_ref());
    }
    #[cfg(not(test))]
    {
        let weak = app.as_weak();
        let spawned = std::thread::Builder::new()
            .name("greycard export preview".into())
            .spawn(move || {
                let new = crate::worker::thumb_key(&path);
                let _ = weak.upgrade_in_event_loop(move |app| {
                    if let Some(state) = crate::STATE.with(|s| s.borrow().clone()) {
                        refreshed(&state, &app, &path, old.as_ref(), new.as_ref());
                    }
                });
            });
        if let Err(e) = spawned {
            tracing::warn!("export preview refresh: {e}");
        }
    }
}

fn refreshed(
    state: &Rc<Shared>,
    app: &App,
    path: &Path,
    old: Option<&(String, u64)>,
    new: Option<&(String, u64)>,
) {
    let Some(worker) = crate::WORKER.with(|w| w.borrow().clone()) else {
        return;
    };
    let Some((hash, _)) = new else {
        return;
    };
    let mut st = state.borrow_mut();
    crate::edited::file_rewritten(&mut st, app, &worker, path, old, Some(hash), Some(hash));
    crate::panel::browser::neighbors_moved(&mut st);
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_edit::{Placement, Sidecar};

    #[test]
    fn dw3_jxl_export_refreshes_tiles_and_keeps_saved_developments() {
        let dir = std::env::temp_dir().join(format!(
            "greycard-dw3-export-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let files = vec![dir.join("source.RW2"), dir.join("result.jxl")];
        for path in &files {
            std::fs::write(path, b"old content").unwrap();
            let mut sidecar = Sidecar::starting_at(&Sidecar::start_of(path));
            let mut edit = sidecar.current().clone();
            edit.light.exposure = 0.75;
            edit.color.saturation = 0.2;
            sidecar.record(edit);
            sidecar.save_unchecked(path, Placement::Beside).unwrap();
        }
        let app = crate::testing::window(files.len());
        let (state, _worker) = crate::testing::state_for(&app, files.clone());
        {
            let mut st = state.borrow_mut();
            st.window.write_sidecars = true;
            for file in 0..2 {
                assert!(crate::rows::reread_file(&mut st, &app, file));
                assert_eq!(st.sidecars[file].current().light.exposure, 0.75);
            }
            st.views.asked_again.clear();
        }
        let before = state.borrow().sidecars.clone();
        let source_key = state.borrow().key_of(0).unwrap();
        let output_key = state.borrow().key_of(1).unwrap();
        std::fs::write(&files[1], b"new exported content").unwrap();
        written(&state, &app, &files[0], &files[1]);
        let st = state.borrow();
        assert!(st.views.asked_again.contains_key(&source_key));
        assert!(st.views.asked_again.contains_key(&output_key));
        assert_eq!(st.sidecars, before, "RAW and JXL edits are preserved");
        drop(st);
        drop(state);
        crate::testing::remove_dir_retry(&dir);
    }
}
