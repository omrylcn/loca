//! Taking one backup: the database and every file it names, into one checked zip, while the server goes on being written.
//!
//! The zip holds what `scripts/storage_snapshot.py` calls a snapshot
//! (`loca.sqlite3`, `attachments/<xx>/<sha256>`, `manifest.json`) and, under
//! `deleted-locas/`, the copies kept of deleted locas. The order is what
//! makes it whole without stopping anyone:
//!
//! 1. The files the live database names now, each read against its hash.
//! 2. The database, copied with `VACUUM INTO` on a read-only connection of
//!    its own: one moment of it, and the store's lock is never held.
//! 3. The files that copy names and step 1 did not have (added meanwhile).
//!    One that was swept after the copy was made leaves the live
//!    database right after its file, so the database is copied again, a few times at most.
//! 4. The copies of deleted locas, after the rows that name them.
//!
//! It is written under `.part`, synced, read back whole with every entry
//! compared to what went in, and only then renamed. Everything is streamed:
//! one attachment (32 MB at most) is in memory at a time, never the database
//! or the zip. Nothing here touches the store or the live files but to read.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufReader, BufWriter, Read, Seek, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::kept_zips::{self, space};
use crate::store::attachments::BlobStore;
use crate::store::backups::copy::{self as database_copy, Attachments, CopyFault};
use crate::store::hex_bytes;

/// Room left on the disk beside a backup, so the Building can go on writing.
const SPARE: u64 = 64 * 1024 * 1024;
/// Times the database is copied before a file that keeps vanishing is
/// reported.
const COPIES: u32 = 3;
/// Entries this large get a zip's 64-bit sizes.
const LARGE: u64 = 4 * 1000 * 1000 * 1000;

/// What a backup is made of.
pub(in crate::hub) struct Source {
    pub database: PathBuf,
    pub files: Option<BlobStore>,
    pub deleted_locas: PathBuf,
}

/// How far a backup is. A test stops, changes or looks at things here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::hub) enum Step {
    /// The folder is there and there is room.
    Begun,
    /// So many bytes of the zip are written.
    Writing(u64),
    FilesRead,
    DatabaseCopied,
    /// Every file the copy names is in the zip.
    FilesComplete,
    /// The zip is written and synced, under its `.part` name.
    Written,
    /// Every entry was read back.
    Checked,
    /// It has its own name; its row still says it is running.
    Renamed,
}

/// The outside of a backup: what is told of each step (an error stops it
/// there) and how much room a folder's disk has.
pub(in crate::hub) struct Watch<'a> {
    pub step: &'a dyn Fn(Step) -> io::Result<()>,
    pub free: &'a dyn Fn(&Path) -> Option<u64>,
}

impl Watch<'_> {
    /// The real disk, and nobody looking.
    pub(in crate::hub) fn real() -> Self {
        Self {
            step: &|_| Ok(()),
            free: &space::free_space,
        }
    }
}

/// Why a stored file cannot go into a backup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::hub) enum FileFault {
    /// It is not there.
    Missing,
    /// Its bytes are not what its name says.
    Damaged,
    /// A link, a folder or the like is in its place.
    NotAFile,
    /// It is there and the server may not or cannot read it.
    Unreadable(io::ErrorKind),
}

/// Where a file is under the data folder, for whoever runs the server.
pub(in crate::hub) fn file_place(sha: &str) -> String {
    format!("attachments/{}/{sha}", sha.get(..2).unwrap_or_default())
}

#[derive(Debug)]
pub(in crate::hub) enum TakeError {
    /// Not enough room to begin.
    NoRoom {
        need: u64,
        free: u64,
    },
    /// The disk filled while it was written.
    DiskFilled,
    /// A file the database names, by its SHA-256, and what is wrong with it.
    File(String, FileFault),
    /// The copy of the database, or the finished zip, did not pass its check.
    Unsound(String),
    /// The backups' folder is a link or a file.
    NotAFolder,
    Io(io::Error),
    Database(rusqlite::Error),
}

impl From<io::Error> for TakeError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Self::DiskFilled,
            io::ErrorKind::NotADirectory => Self::NotAFolder,
            // What reading the zip back says of a wrong checksum.
            io::ErrorKind::InvalidData => Self::Unsound(error.to_string()),
            _ => Self::Io(error),
        }
    }
}

impl From<rusqlite::Error> for TakeError {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(rusqlite::ErrorCode::DiskFull) => Self::DiskFilled,
            Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase) => {
                Self::Unsound(error.to_string())
            }
            _ => Self::Database(error),
        }
    }
}

impl From<CopyFault> for TakeError {
    fn from(fault: CopyFault) -> Self {
        match fault {
            CopyFault::Sqlite(error) => error.into(),
            CopyFault::Unsound(said) => Self::Unsound(said),
        }
    }
}

impl From<zip::result::ZipError> for TakeError {
    fn from(error: zip::result::ZipError) -> Self {
        match error {
            zip::result::ZipError::Io(error) => error.into(),
            other => Self::Unsound(other.to_string()),
        }
    }
}

fn size_in_words(bytes: u64) -> String {
    const MB: u64 = 1024 * 1024;
    if bytes >= 10 * 1024 * MB {
        format!("{} GB", bytes / (1024 * MB))
    } else {
        format!("{} MB", bytes.div_ceil(MB))
    }
}

impl TakeError {
    /// For the server's log: the cause under the sentence.
    pub(in crate::hub) fn detail(&self) -> String {
        match self {
            Self::Unsound(said) => format!("not sound: {said}"),
            Self::Database(error) => format!("the database: {error}"),
            Self::Io(error) => error.to_string(),
            // Its name, its loca and its people are never in the log: it may
            // be a private conversation's.
            Self::File(sha, fault) => format!("{}: {fault:?}", file_place(sha)),
            _ => self.sentence(),
        }
    }

    /// Why, for the Master: what happened and what to do. Of a file it says
    /// only that: `lost_file.rs` knows which file it is.
    pub(in crate::hub) fn sentence(&self) -> String {
        match self {
            Self::NoRoom { need, free } => format!(
                "The server's disk is too full: a backup needs {} free and there is {}. Delete a backup in the list, or make room on the server.",
                size_in_words(*need),
                size_in_words(*free)
            ),
            Self::DiskFilled => "The server's disk filled up while the backup was written. Delete a backup in the list, or make room on the server.".into(),
            Self::File(sha, _) => format!(
                "A file cannot go into the backup, so it would not be whole: {}.",
                file_place(sha)
            ),
            Self::Unsound(_) => "The copy did not pass its check, so it was not kept. Whoever runs the server should look at the disk and at the server's log.".into(),
            Self::NotAFolder => "The backups' folder on the server is a link or a file, not a folder. Whoever runs the server moves it away; the server makes its own.".into(),
            Self::Io(error) => format!("The backup could not be written on the server ({}). The server's log says more.", error.kind()),
            Self::Database(_) => "The database could not be copied. The server's log says more.".into(),
        }
    }
}

/// Take one backup into `<dir>/<file>`. Its size, or why there is none; then
/// nothing of it is left behind.
pub(in crate::hub) fn take(
    source: &Source,
    dir: &Path,
    file: &str,
    watch: &Watch<'_>,
) -> Result<u64, TakeError> {
    kept_zips::own_dir(dir)?;
    let need = room_needed(source)?;
    if let Some(free) = (watch.free)(dir).filter(|free| *free < need) {
        return Err(TakeError::NoRoom { need, free });
    }
    (watch.step)(Step::Begun)?;
    let copy = DatabaseCopy(dir.join(format!("{file}.db.part")));
    let written = std::cell::RefCell::new(Entries::new());
    let bytes = kept_zips::write_file(
        dir,
        file,
        |out| fill(source, &copy.0, out, &mut written.borrow_mut(), watch),
        |part| {
            (watch.step)(Step::Written)?;
            read_back(part, &written.borrow())?;
            Ok((watch.step)(Step::Checked)?)
        },
    )?;
    (watch.step)(Step::Renamed)?;
    Ok(bytes)
}

/// The copy of the database on its way into the zip: gone when the backup
/// ends, however it ends.
struct DatabaseCopy(PathBuf);

impl Drop for DatabaseCopy {
    fn drop(&mut self) {
        match fs::remove_file(&self.0) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                tracing::warn!(%error, path = %self.0.display(), "backup: the database's copy could not be removed; the next start removes it")
            }
            _ => {}
        }
    }
}

/// The most a backup can take: the copy, and a zip in which nothing shrank.
fn room_needed(source: &Source) -> Result<u64, TakeError> {
    let files: i64 = database_copy::live_attachments(&source.database)?
        .values()
        .sum();
    Ok(2 * space::database_size(&source.database)
        + files.max(0) as u64
        + space::folder_size(&source.deleted_locas)
        + SPARE)
}

/// Each entry of the zip: the SHA-256 of its bytes, and how many.
type Entries = BTreeMap<String, (String, u64)>;

fn attachment_entry(sha: &str) -> String {
    file_place(sha)
}

fn fill(
    source: &Source,
    copy: &Path,
    out: fs::File,
    written: &mut Entries,
    watch: &Watch<'_>,
) -> Result<fs::File, TakeError> {
    let mut zip = Zip {
        zip: zip::ZipWriter::new(BufWriter::new(Told {
            file: out,
            bytes: 0,
            step: watch.step,
        })),
        written,
    };
    // 1. The files named now. One that cannot be read is left for step 3,
    // where the copy says whether it still matters.
    for sha in database_copy::live_attachments(&source.database)?.keys() {
        if let Ok(bytes) = read_attachment(source, sha) {
            zip.add(
                &attachment_entry(sha),
                bytes.as_slice(),
                bytes.len() as u64,
                false,
            )?;
        }
    }
    (watch.step)(Step::FilesRead)?;
    // 2 and 3.
    let mut tries = 0;
    let contents = loop {
        tries += 1;
        copy_database(&source.database, copy)?;
        (watch.step)(Step::DatabaseCopied)?;
        let contents = database_copy::check_copy(copy)?;
        match add_missing_files(source, &contents.attachments, &mut zip) {
            Err(TakeError::File(_, FileFault::Missing)) if tries < COPIES => continue,
            other => other?,
        }
        break contents;
    };
    (watch.step)(Step::FilesComplete)?;
    // 4.
    for name in contents
        .deleted_locas
        .iter()
        .filter(|name| kept_zips::is_finished(name))
    {
        match open_deleted_loca(source, name) {
            Ok(file) => {
                let size = file.metadata()?.len();
                zip.add(&format!("deleted-locas/{name}"), file, size, false)?;
            }
            // The Master's list says it is missing; the backup is whole
            // without it.
            Err(error) => {
                tracing::warn!(%error, file = %name, "backup: a deleted loca's copy is left out")
            }
        }
    }
    let database = fs::File::open(copy)?;
    let size = database.metadata()?.len();
    zip.add("loca.sqlite3", database, size, true)?;
    let manifest = serde_json::to_vec(&serde_json::json!({
        "format": 1,
        "database_sha256": zip.written["loca.sqlite3"].0,
        "attachments": contents.attachments,
    }))
    .map_err(io::Error::other)?;
    zip.add(
        "manifest.json",
        manifest.as_slice(),
        manifest.len() as u64,
        true,
    )?;
    let out = zip.zip.finish()?;
    Ok(out.into_inner().map_err(|e| e.into_error())?.file)
}

/// The zip being written, and the hash of everything that went in.
struct Zip<'a, W: Write + Seek> {
    zip: zip::ZipWriter<W>,
    written: &'a mut Entries,
}

impl<W: Write + Seek> Zip<'_, W> {
    fn add(
        &mut self,
        name: &str,
        from: impl Read,
        size: u64,
        shrink: bool,
    ) -> Result<(), TakeError> {
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(if shrink {
                zip::CompressionMethod::Deflated
            } else {
                zip::CompressionMethod::Stored
            })
            .unix_permissions(0o600)
            .large_file(size >= LARGE);
        self.zip.start_file(name, options)?;
        let went = copy_hashed(from, &mut self.zip)?;
        self.written.insert(name.to_string(), went);
        Ok(())
    }
}

/// Copy `from` to `to`, 64 KiB at a time; the SHA-256 of what went through,
/// and how much it was.
fn copy_hashed(mut from: impl Read, to: &mut impl Write) -> io::Result<(String, u64)> {
    let mut hash = Sha256::new();
    let mut size = 0;
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        match from.read(&mut buffer) {
            Ok(0) => return Ok((hex_bytes(&hash.finalize()), size)),
            Ok(n) => {
                size += n as u64;
                hash.update(&buffer[..n]);
                to.write_all(&buffer[..n])?;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// The zip's file, saying each write to whoever watches.
struct Told<'a> {
    file: fs::File,
    bytes: u64,
    step: &'a dyn Fn(Step) -> io::Result<()>,
}

impl Write for Told<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        (self.step)(Step::Writing(self.bytes))?;
        let n = self.file.write(buffer)?;
        self.bytes += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Seek for Told<'_> {
    fn seek(&mut self, to: io::SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

fn copy_database(database: &Path, copy: &Path) -> Result<(), TakeError> {
    // A copy of an earlier try goes. Then an empty private file: SQLite
    // writes into it, and refuses one that holds anything.
    match fs::remove_file(copy) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    drop(kept_zips::create_private(copy)?);
    let into = copy
        .to_str()
        .ok_or_else(|| io::Error::other("the database's folder has a name that is not text"))?;
    Ok(database_copy::copy_database(database, into)?)
}

/// One attachment's bytes, only if they are what its name says.
fn read_attachment(source: &Source, sha: &str) -> Result<Vec<u8>, TakeError> {
    let fault = |fault| TakeError::File(sha.to_string(), fault);
    let files = source
        .files
        .as_ref()
        .ok_or_else(|| fault(FileFault::Missing))?;
    files.read(sha).map_err(|error| {
        // Something else in the file's place, a link for one, is not it.
        let other = files
            .path_for(sha)
            .and_then(|path| fs::symlink_metadata(path).ok())
            .is_some_and(|m| !m.file_type().is_file());
        match error.kind() {
            _ if other => fault(FileFault::NotAFile),
            io::ErrorKind::NotFound => fault(FileFault::Missing),
            io::ErrorKind::InvalidData => fault(FileFault::Damaged),
            kind => fault(FileFault::Unreadable(kind)),
        }
    })
}

fn add_missing_files<W: Write + Seek>(
    source: &Source,
    named: &Attachments,
    zip: &mut Zip<'_, W>,
) -> Result<(), TakeError> {
    for (sha, size) in named {
        // A name that is no hash would not be a path inside the zip.
        if source
            .files
            .as_ref()
            .and_then(|f| f.path_for(sha))
            .is_none()
        {
            return Err(TakeError::Unsound(
                "the index names a file by something that is no hash".into(),
            ));
        }
        let entry = attachment_entry(sha);
        if !zip.written.contains_key(&entry) {
            let bytes = read_attachment(source, sha)?;
            zip.add(&entry, bytes.as_slice(), bytes.len() as u64, false)?;
        }
        if i64::try_from(zip.written[&entry].1) != Ok(*size) {
            return Err(TakeError::Unsound(format!(
                "the index gives {} another size",
                file_place(sha)
            )));
        }
    }
    Ok(())
}

fn open_deleted_loca(source: &Source, name: &str) -> io::Result<fs::File> {
    kept_zips::real_dir(&source.deleted_locas)?;
    kept_zips::open_no_follow(&source.deleted_locas.join(name))
}

/// Read the zip this server has just written, whole, and compare every entry
/// with what went in: each is there, with its bytes and its checksum, and
/// nothing else is. That the database in it is sound was checked before it
/// went in (`check_copy`). It is for nothing but a zip made here a moment ago:
/// it knows no other, and says nothing of one found in the folder.
fn read_back(part: &Path, written: &Entries) -> Result<(), TakeError> {
    let mut zip = zip::ZipArchive::new(BufReader::new(fs::File::open(part)?))?;
    if zip.len() != written.len() {
        return Err(TakeError::Unsound("the zip lacks entries".into()));
    }
    for (name, went_in) in written {
        let entry = zip.by_name(name)?;
        if copy_hashed(entry, &mut io::sink())? != *went_in {
            return Err(TakeError::Unsound("the zip reads back changed".into()));
        }
    }
    Ok(())
}
