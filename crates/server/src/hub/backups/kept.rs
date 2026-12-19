//! Which backups are kept: their order, the nights beyond the Master's number, and the zips found in the folder that no row named.
//!
//! **Order.** Those this server took are in the order of their rows, never
//! of the clock, which may move. One that was found (an older database was
//! put back, or somebody copied a zip into the folder) has only its name to
//! say when it is of: it takes its place by that time, and one named after a
//! time still to come, which cannot be, is last.
//!
//! **The number.** The newest `keep` nightly backups this server took stay,
//! counting those whose file is there with the size it was finished with;
//! every nightly one it took before those goes. They go just before a
//! night's backup is taken, so that fewer nights make room on a full disk,
//! and after a good one. Never when the number is changed: it is saved as it
//! is typed, and "1" on the way to "14" must delete nothing.
//!
//! **Found zips** are outside the number. This server did not take them and
//! does not read them, so it can say nothing of what is in one: it never
//! counts as a night, is never the last backup, and goes only when the
//! Master deletes it.

use std::path::Path;

use super::{BackupError, NIGHTLY_LABEL};
use crate::hub::Hub;
use crate::kept_zips;
use crate::store::backups::{BackupKind, BackupRow, BackupState};

/// `rows` as they are read (the last written first) in the order they are
/// listed and kept in: the newest first.
pub(super) fn in_order(rows: Vec<BackupRow>, now: u64) -> Vec<BackupRow> {
    let (mut found, mut order): (Vec<_>, Vec<_>) = rows.into_iter().partition(|row| row.found);
    // The oldest first, so that each newer one lands before it; those of a
    // time to come after all others, at the end.
    found.sort_by_key(|row| (row.started_at > now, row.started_at));
    for row in found {
        let older = |other: &BackupRow| other.started_at <= row.started_at;
        let place = (row.started_at <= now)
            .then(|| order.iter().position(older))
            .flatten()
            .unwrap_or(order.len());
        order.insert(place, row);
    }
    order
}

/// The nightly backups this server took, of `rows` (the last written first),
/// beyond the newest `keep` whose file is as it was finished.
pub(super) fn beyond<'a>(rows: &'a [BackupRow], keep: u32, dir: &Path) -> Vec<&'a BackupRow> {
    let mut kept = 0;
    rows.iter()
        .filter(|row| row.state == BackupState::Done && row.kind == BackupKind::Nightly)
        .filter(|row| !row.found)
        .filter(|row| {
            if kept >= keep {
                return true;
            }
            let as_finished = kept_zips::is_there(dir, &row.file)
                && kept_zips::space::file_size(&dir.join(&row.file)) == row.bytes;
            kept += u32::from(as_finished);
            false
        })
        .collect()
}

impl Hub {
    /// Remove the nights beyond the Master's number, each file first.
    pub(super) fn prune_backups(&self, dir: &Path) {
        let (settings, rows) = match (self.store.backup_settings(), self.store.backups()) {
            (Ok(settings), Ok(rows)) => (settings.unwrap_or_default(), rows),
            (Err(error), _) | (_, Err(error)) => {
                tracing::error!(%error, "backup: older ones could not be looked at");
                return;
            }
        };
        for row in beyond(&rows, settings.keep, dir) {
            let _ = self.drop_backup(dir, row, "newer nights are kept");
        }
    }

    pub(super) fn drop_backup(
        &self,
        dir: &Path,
        row: &BackupRow,
        why: &str,
    ) -> Result<(), BackupError> {
        // The name is the server's own; a stored name that is not is never
        // followed, nor a folder that is a link.
        let removed = match kept_zips::real_dir(dir) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
            Ok(()) if kept_zips::is_finished(&row.file) => {
                kept_zips::remove_kept(&dir.join(&row.file), "a backup", why)
            }
            Ok(()) => Ok(()),
        };
        removed.map_err(|_| BackupError::FileStuck)?;
        self.store
            .forget_backup(&row.id)
            .map_err(|_| BackupError::Storage)
    }

    /// List every finished zip of `names` that no row of `rows` names.
    pub(super) fn list_found_backups(&self, dir: &Path, names: &[String], rows: &[BackupRow]) {
        let unlisted = names
            .iter()
            .filter(|name| !rows.iter().any(|row| row.file == **name))
            .filter(|name| kept_zips::is_there(dir, name))
            .filter_map(|name| kept_zips::read_name(name).map(|read| (name, read)));
        for (file, read) in unlisted {
            let row = BackupRow {
                id: read.id.to_string(),
                file: file.clone(),
                kind: if read.label == NIGHTLY_LABEL {
                    BackupKind::Nightly
                } else {
                    BackupKind::Hand
                },
                night: None,
                asked_by: None,
                started_at: read.at,
                finished_at: Some(read.at),
                bytes: kept_zips::space::file_size(&dir.join(file)),
                state: BackupState::Done,
                reason: None,
                found: true,
            };
            match self.store.adopt_backup(&row) {
                Ok(()) => tracing::info!(file, "backup: a zip no entry named is listed"),
                Err(error) => {
                    tracing::error!(%error, file, "backup: a zip no entry named could not be listed")
                }
            }
        }
    }
}
