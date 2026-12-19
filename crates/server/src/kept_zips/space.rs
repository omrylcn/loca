//! How much room a kept folder takes, and how much is left on its disk.

use std::path::Path;

/// Bytes a file takes; 0 when it is not there. A link is not followed.
pub(crate) fn file_size(path: &Path) -> u64 {
    std::fs::symlink_metadata(path).map_or(0, |m| m.len())
}

/// Bytes of a database file with the log SQLite keeps beside it.
pub(crate) fn database_size(database: &Path) -> u64 {
    let log = |end: &str| {
        let mut path = database.as_os_str().to_owned();
        path.push(end);
        file_size(Path::new(&path))
    };
    log("") + log("-wal") + log("-shm")
}

/// Bytes of every file in a kept folder (`super::names_in`); 0 when there is
/// none, or a link in its place.
pub(crate) fn folder_size(dir: &Path) -> u64 {
    super::names_in(dir)
        .unwrap_or_default()
        .iter()
        .map(|name| file_size(&dir.join(name)))
        .sum()
}

/// Bytes this server may still write where `dir` is; `None` where the system
/// does not say.
#[cfg(unix)]
pub(crate) fn free_space(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut said = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `path` is a C string that lives through the call, and `said`
    // is read only after the call says it filled it.
    let said = unsafe {
        if libc::statvfs(path.as_ptr(), said.as_mut_ptr()) != 0 {
            return None;
        }
        said.assume_init()
    };
    #[allow(clippy::unnecessary_cast)] // their width differs between systems
    Some((said.f_bavail as u64).saturating_mul(said.f_frsize as u64))
}

#[cfg(windows)]
pub(crate) fn free_space(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0_u64;
    // SAFETY: `wide` ends in a zero and lives through the call; the two
    // totals nobody asks for may be null.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn free_space(_dir: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_folder_is_the_sum_of_its_files_and_a_database_counts_its_log() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: usize| {
            std::fs::write(dir.path().join(name), vec![0_u8; bytes]).unwrap();
        };
        file("loca.db", 100);
        file("loca.db-wal", 20);
        assert_eq!(super::database_size(&dir.path().join("loca.db")), 120);
        assert_eq!(super::folder_size(dir.path()), 120);
        assert_eq!(super::folder_size(&dir.path().join("none")), 0);
    }

    #[test]
    fn a_real_folder_has_room_and_a_missing_one_says_nothing() {
        let dir = tempfile::tempdir().unwrap();
        assert!(super::free_space(dir.path()).is_some_and(|free| free > 0));
        assert_eq!(super::free_space(&dir.path().join("not-there")), None);
    }
}
