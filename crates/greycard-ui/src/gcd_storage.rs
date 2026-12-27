//! Opt-in DW10 JXL GCD mirroring. The existing external GCD remains the
//! session's working copy; do not bypass checked-save or index machinery.
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};

use greycard_edit::Placement;
use greycard_edit_io::embedded_gcd::{self, LiveMode, LiveResult};
use greycard_edit_io::on_disk::{FrameShape, Fresh, Trouble};
use greycard_library::held::{Held, Knows};

use crate::{App, State, tr};

// GUI process only; no preference is globally enabled inside the library
// or in headless export. All writes still respect --no-sidecars.
static MODE: AtomicU8 = AtomicU8::new(0);
// Serialize GUI read/mirror operations for JXLs. The regular checked save
// remains in charge of the external working copy. Other applications must
// not write the same image simultaneously; validation detects observed races.
static GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn set_mode(name: &str) {
    MODE.store(
        match name {
            "External" => 1,
            "Embedded" => 2,
            _ => 0,
        },
        Ordering::Relaxed,
    );
}
pub(crate) fn mode_name() -> &'static str {
    match MODE.load(Ordering::Relaxed) {
        1 => "External",
        2 => "Embedded",
        _ => "Off",
    }
}
fn mode() -> Option<LiveMode> {
    match MODE.load(Ordering::Relaxed) {
        1 => Some(LiveMode::External),
        2 => Some(LiveMode::Embedded),
        _ => None,
    }
}
fn jxl(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("jxl"))
}

pub(crate) fn read_for_editor(
    path: &Path,
    sidecars: Option<Placement>,
    fresh: Fresh,
    shape: FrameShape,
    knows: Knows,
) -> Held {
    if let (Some(placement), Some(mode)) = (sidecars, mode())
        && jxl(path)
    {
        let _guard = GATE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Err(e) = embedded_gcd::prepare_live(path, placement, mode) {
            tracing::warn!("{}: embedded GCD not synchronized: {e}", path.display());
            // Never replace a failed/ambiguous embedded read with a fresh
            // edit; the row machinery will refuse writes to this frame.
            let mut held = greycard_library::held::from_nothing(path, fresh, knows.lift);
            held.trouble = Some(Trouble::Unreadable(format!("GCD sync: {e}")));
            return held;
        }
        return greycard_library::held::from_disk_knowing(path, sidecars, fresh, shape, knows);
    }
    greycard_library::held::from_disk_knowing(path, sidecars, fresh, shape, knows)
}

/// Invoked only after a normal, successful checked external save.
pub(crate) fn after_save(st: &State, path: &Path) {
    let (Some(mode), Some(placement)) = (mode(), st.window.sidecars()) else {
        return;
    };
    if st.window.batch
        || !jxl(path)
        || st
            .file_by_path(path)
            .is_some_and(|f| crate::sync::followed(st, f))
    {
        return;
    }
    let _guard = GATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match embedded_gcd::mirror_live(path, placement, mode) {
        Ok(LiveResult::ArchivedOnly) => {
            tracing::info!("{}: archived converter GCD not activated", path.display())
        }
        Ok(_) => {}
        Err(e) => {
            tracing::warn!(
                "{}: external GCD saved; embedded sync failed: {e}",
                path.display()
            );
            if let Some(app) = st.window.app.upgrade() {
                app.set_status(
                    tr!(
                        "External GCD saved; JPEG XL synchronization failed: {e}",
                        e = e
                    )
                    .into(),
                );
            }
        }
    }
}

/// A deliberate sync of the current frame from Settings, then re-read
/// through the original row/sidecar machinery so its known bytes, cache,
/// versions and history follow the winning copy.
pub(crate) fn sync_current(st: &mut State, app: &App) {
    let Some(mode) = mode() else {
        app.set_settings_note(tr!("Choose a GCD synchronization mode first.").into());
        return;
    };
    let Some(placement) = st.window.sidecars() else {
        return;
    };
    if !crate::panel::saves::finish(st, Some(std::time::Duration::from_secs(2))) {
        app.set_settings_note(tr!("Wait for sidecar saves to finish.").into());
        return;
    }
    let Some(file) = st.current.and_then(|c| st.file_at(c)) else {
        return;
    };
    let path = st.files[file].clone();
    if !jxl(&path)
        || st.window.batch
        || crate::sync::followed(st, file)
        || !crate::sidecars::file_writable(st, file)
        || st.work.unsaved.edits.contains(&path)
    {
        app.set_settings_note(tr!("Open a writable JPEG XL with its edits saved first.").into());
        return;
    }
    let result = {
        let _guard = GATE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        embedded_gcd::prepare_live(&path, placement, mode).and_then(|r| {
            if r == LiveResult::ArchivedOnly {
                Ok(r)
            } else {
                embedded_gcd::mirror_live(&path, placement, mode)
            }
        })
    };
    match result {
        Ok(LiveResult::ArchivedOnly) => app.set_settings_note(
            tr!("This JPEG XL contains an archival GCD, not an active edit.").into(),
        ),
        Ok(_) => {
            let knows = st.from_row[file].knows();
            let held =
                crate::rows::from_disk_knowing(&path, Some(placement), st.window.fresh(), knows);
            if crate::rows::retake_file(st, app, file, held) {
                crate::library::sidecar_written(st, file);
                app.set_settings_note(
                    tr!("GCD synchronization checked. The working GCD was retained.").into(),
                );
            } else {
                app.set_settings_note(
                    tr!("Reopen the photograph to read its synchronized GCD.").into(),
                );
            }
        }
        Err(e) => app.set_settings_note(tr!("GCD synchronization failed: {e}", e = e).into()),
    }
}
