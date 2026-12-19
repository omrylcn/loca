//! What the Building takes on the server's disk, by part, and what is free there, for the Master.

use super::Hub;
use crate::kept_zips::space;

/// Bytes of each part. On a memory-only server nothing is on disk: every
/// part is 0 and `kept_on_disk` is false.
#[derive(Debug, Default, serde::Serialize)]
pub struct Space {
    pub kept_on_disk: bool,
    /// Messages, notes, settings: the database and SQLite's log beside it.
    pub database: u64,
    /// The files shared in locas, and people's pictures.
    pub files: u64,
    pub backups: u64,
    /// The copies kept of deleted locas.
    pub deleted_locas: u64,
    /// Still free where the database is; `null` where the system does not
    /// say.
    pub free: Option<u64>,
}

impl Hub {
    pub fn space(&self) -> Space {
        let Some(database) = self.store.database_file() else {
            return Space::default();
        };
        let folder =
            |dir: Option<std::path::PathBuf>| dir.map_or(0, |dir| space::folder_size(&dir));
        Space {
            kept_on_disk: true,
            database: space::database_size(&database),
            files: self.store.attachments_size(),
            backups: folder(self.store.backups_dir()),
            deleted_locas: folder(self.store.deleted_copies_dir()),
            free: database.parent().and_then(space::free_space),
        }
    }
}
