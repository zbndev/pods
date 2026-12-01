//! The last case reading in `case.json` beside the state file, read once at start, written when the reading changes and removed when it is forgotten.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use pods_core::case_memory::{self, CaseMemory};
use tokio::sync::watch;
use tokio::task::spawn_blocking;
use tokio::time::timeout;

use super::owner_file::{Failures, WriteError};
use super::prefs::RETRY_PAUSE;
use super::{log, owner_file};

pub(super) const FILE_NAME: &str = "case.json";

/// The memory kept at the last stop, or none when the file is absent or unreadable.
pub(super) fn load(path: &Path) -> Option<CaseMemory> {
    let text = match owner_file::read_private(path) {
        Ok(Some(bytes)) => String::from_utf8_lossy(&bytes).into_owned(),
        Ok(None) => return None,
        Err(error) => {
            log(&format!("case: cannot read {}: {error}", path.display()));
            return None;
        }
    };
    case_memory::parse(&text)
        .inspect_err(|error| log(&format!("case: {} unreadable: {error}", path.display())))
        .ok()
}

/// Seconds since the Unix epoch; a clock before it reads as 0, which no kept reading is fresh at.
#[expect(
    clippy::disallowed_types,
    reason = "a reading kept across restarts needs the wall clock; the core still takes it as an input"
)]
pub(super) fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Saves each memory that differs from `written`, the one loaded at start, a failed one again every `RETRY_PAUSE`; once the driver drops the sender it makes one last try and returns.
pub(super) async fn follow(
    mut changes: watch::Receiver<Option<CaseMemory>>,
    path: PathBuf,
    mut written: Option<CaseMemory>,
) {
    let mut failures = Failures::new(format!("case: {} is saved again", path.display()));
    loop {
        let open = if failures.failing() {
            // The owed memory waits out the pause, unless a newer one or the stop comes first.
            timeout(RETRY_PAUSE, changes.changed())
                .await
                .unwrap_or(Ok(()))
                .is_ok()
        } else {
            changes.changed().await.is_ok()
        };
        let latest = *changes.borrow_and_update();
        // A failing removal leaves `written` none like the latest, so the failure alone owes another try.
        if latest != written || failures.failing() {
            let target = path.clone();
            let text = latest.as_ref().map(case_memory::render);
            match spawn_blocking(move || save(&target, text.as_deref())).await {
                // After a failure the file may hold either memory, so the next attempt saves the latest.
                Ok(result) => {
                    written = if result.is_ok() { latest } else { None };
                    failures.note(result);
                }
                Err(error) => {
                    written = None;
                    log(&format!("case: the write did not finish: {error}"));
                }
            }
        }
        if !open {
            return;
        }
    }
}

/// Writes `text` to `path`, or removes the file and syncs its directory when there is no memory; a file already gone counts as removed.
fn save(path: &Path, text: Option<&str>) -> Result<(), String> {
    let Some(text) = text else {
        return match fs::remove_file(path) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                Err(format!("case: cannot remove {}: {error}", path.display()))
            }
            // A retry after a failed sync finds the file gone, so the directory is synced either way.
            Ok(()) | Err(_) => match path.parent().map_or(Ok(()), owner_file::sync_directory) {
                // A directory that is gone holds no entry to keep.
                Err(WriteError::SyncDirectory(_, cause)) if cause.kind() == ErrorKind::NotFound => {
                    Ok(())
                }
                synced => {
                    synced.map_err(|step| format!("case: cannot remove {}: {step}", path.display()))
                }
            },
        };
    };
    owner_file::write(path, text.as_bytes())
        .map_err(|step| format!("case: cannot write {}: {step}", path.display()))
}

#[cfg(test)]
mod tests;
