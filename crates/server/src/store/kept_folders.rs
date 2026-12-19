//! Where the server keeps files beside its database: each folder named after the database file, with a suffix of its own.

use std::path::PathBuf;

use super::attachments::BlobStore;
use super::Store;

impl Store {
    /// The database file, as an absolute path; `None` for a memory-only
    /// store.
    pub(crate) fn database_file(&self) -> Option<PathBuf> {
        let c = self.conn()?;
        std::path::absolute(c.path().filter(|p| !p.is_empty())?).ok()
    }

    /// `<database file><suffix>` beside the database, as an absolute path
    /// (the Master is told it whole). Named after the database file, as
    /// SQLite's `-wal` is, so two databases in one folder never share theirs.
    pub(crate) fn folder_beside(&self, suffix: &str) -> Option<PathBuf> {
        let database = self.database_file()?;
        let name = database.file_name()?.to_string_lossy().into_owned();
        Some(database.parent()?.join(format!("{name}{suffix}")))
    }

    /// Bytes of every attachment file the index names.
    pub(crate) fn attachments_size(&self) -> u64 {
        let Some(c) = self.conn() else {
            return 0;
        };
        c.query_row(
            "SELECT COALESCE(SUM(size), 0) FROM attachment_blobs",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map_or_else(
            |error| {
                tracing::warn!(%error, "could not read the size of the attachments");
                0
            },
            |bytes| bytes.max(0) as u64,
        )
    }

    /// The attachment files, for whoever copies them all.
    pub(crate) fn attachment_files(&self) -> Option<BlobStore> {
        self.blobs.clone()
    }
}
