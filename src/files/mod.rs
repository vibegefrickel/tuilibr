//! The atomic write of a file: a temp file beside it, the bytes, `fsync` and a rename.
//!
//! A reader of the path sees the old file or the new file, never half a file. A crash between the
//! create and the rename leaves a temp file. Each temp file has a name of its own,
//! `.<name>.<pid>.<sequence>.tmp`, so two writers of one path never write into each other, and the
//! leading dot and the fixed end keep the name apart from every file of the app.
//! `remove_stale_temps` removes the temp files that a crash left, and `remove_stale_temps_of`
//! only those of one file. `write_atomic_unsynced` skips the `fsync`, for a cache file.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[cfg(test)]
mod tests;

/// The end of each temp file name.
const TEMP_SUFFIX: &str = ".tmp";

/// Writes `bytes` to `path` through a temp file in the same folder, so that a crash never leaves
/// half a file.
///
/// If the parent folder is missing, the write makes it first. The temp file gets `mode` (for
/// example `0o600` for a file with a token, from the first byte on), else the mode of the old
/// file, else the default mode of the process.
/// After the write, `fsync` puts the bytes on the disk, and the rename replaces `path` in one step.
/// Then `fsync` of the folder keeps the rename after a crash of the system. A failed step removes
/// the temp file and leaves the old file as it was.
///
/// A crash between the create and the rename leaves one temp file beside `path`. Call
/// `remove_stale_temps` on the folder at the start of the app, so these files do not collect.
/// If `path` is a symlink, the write goes to the target, also when the target is missing. A
/// missing folder of the target gives `NotFound`: the write makes no folder there. The
/// temp file then sits beside the target, and the sweep of the folder of the link does not remove
/// it.
pub fn write_atomic(path: &Path, bytes: &[u8], mode: Option<u32>) -> io::Result<()> {
    write_atomic_with(path, bytes, mode, DiskSync::Full)
}

/// `write_atomic` without the `fsync`, for a cache file that the app can make again.
///
/// On macOS, `fsync` of the standard library is `F_FULLFSYNC` and waits for the disk, which costs
/// milliseconds per file. Without it, a reader still sees the old file or the new file. Only a
/// crash of the system, not of the app, can leave a short or empty file at `path`.
pub fn write_atomic_unsynced(path: &Path, bytes: &[u8], mode: Option<u32>) -> io::Result<()> {
    write_atomic_with(path, bytes, mode, DiskSync::None)
}

/// Whether the bytes of a temp file go to the disk before the rename.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiskSync {
    /// `sync_all` before the rename.
    Full,
    /// No sync: the system writes the bytes later.
    None,
}

/// The steps of `write_atomic` with the `sync` of the caller.
fn write_atomic_with(
    path: &Path,
    bytes: &[u8],
    mode: Option<u32>,
    sync: DiskSync,
) -> io::Result<()> {
    // The folder of `path` can be new. The folder of a link target must exist: a write must not
    // make a folder that the owner of the link plans to clone later.
    make_parent(path)?;
    // A symlink keeps its place: the write goes to the target, also when the target is missing.
    // A missing file keeps `path`.
    // shortcut: a missing target resolves one link level, so a chain or a loop of dangling links
    // ends as a regular file, until an app needs more.
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| {
        fs::read_link(path).map_or_else(
            |_| path.to_path_buf(),
            |target| path.parent().unwrap_or_else(|| Path::new("")).join(target),
        )
    });
    let path = resolved.as_path();
    // A crashed process with the same pid can leave a temp file with the next name. That file
    // gives `AlreadyExists`, and the next name goes around it.
    for _ in 1..TEMP_ATTEMPTS {
        match write_through_temp(path, bytes, mode, sync) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            written => return written,
        }
    }
    write_through_temp(path, bytes, mode, sync)
}

/// The number of temp names that `write_atomic` tries before it gives up.
const TEMP_ATTEMPTS: usize = 8;

/// One write through a new temp name. A temp file of another process stays.
fn write_through_temp(
    path: &Path,
    bytes: &[u8],
    mode: Option<u32>,
    sync: DiskSync,
) -> io::Result<()> {
    let temp = temp_path(path)?;
    let written = write_and_rename(&temp, path, bytes, mode, sync);
    if written
        .as_ref()
        .is_err_and(|error| error.kind() != io::ErrorKind::AlreadyExists)
    {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "the write error matters more, and a left temp file goes with the next sweep"
        )]
        let _ = fs::remove_file(&temp);
    }
    written
}

/// The create, the write, the `fsync` and the rename of `write_atomic`.
fn write_and_rename(
    temp: &Path,
    path: &Path,
    bytes: &[u8],
    mode: Option<u32>,
    sync: DiskSync,
) -> io::Result<()> {
    let old = fs::metadata(path).ok().map(|old| old.permissions());
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    // The old mode goes in at the create: the umask only removes bits, so no other user can open
    // the temp file of a private file.
    if let Some(mode) = mode.or_else(|| old.as_ref().map(PermissionsExt::mode)) {
        options.mode(mode);
    }
    let mut file = options.open(temp)?;
    file.write_all(bytes)?;
    if mode.is_none()
        && let Some(old) = old
    {
        // The set comes after the write: a write clears setuid and setgid on some systems. It
        // brings back the bits that the umask removed.
        file.set_permissions(old)?;
    }
    if sync == DiskSync::Full {
        file.sync_all()?;
    }
    drop(file);
    fs::rename(temp, path)?;
    if sync == DiskSync::Full
        && let Some(folder) = path.parent()
    {
        // The folder sync makes the rename last after a crash of the system.
        #[expect(
            clippy::let_underscore_must_use,
            reason = "the new file is complete at `path`, and the folder sync only narrows a crash window"
        )]
        let _ = fs::File::open(folder).and_then(|folder| folder.sync_all());
    }
    Ok(())
}

/// A temp file name of its own beside `path`: `.<name>.<pid>.<sequence>.tmp`. An app that writes
/// through another API (an image encoder) takes this name and renames the file itself.
pub fn temp_path(path: &Path) -> io::Result<PathBuf> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    sibling_path(
        path,
        &format!(
            ".{}.{}{TEMP_SUFFIX}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ),
    )
}

/// Makes the folder of `path` with its parents. A bare file name needs no folder.
pub(crate) fn make_parent(path: &Path) -> io::Result<()> {
    match path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        Some(parent) => fs::create_dir_all(parent),
        None => Ok(()),
    }
}

/// `.<name><suffix>` in the folder of `path`, for a temp or part copy beside the final file.
pub(crate) fn sibling_path(path: &Path, suffix: &str) -> io::Result<PathBuf> {
    let name = path.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} has no file name", path.display()),
        )
    })?;
    let mut sibling = OsString::from(".");
    sibling.push(name);
    sibling.push(suffix);
    Ok(path.with_file_name(sibling))
}

/// The final name of a temp file name, or `None` for any other name, so that a scan of a cache
/// folder skips the temp files.
///
/// The name must be exactly `.<name>.<pid>.<sequence>.tmp`, so `.state.json.old.1.0.tmp` belongs
/// to `state.json.old` and not to `state.json`.
pub fn temp_target(file_name: &str) -> Option<&str> {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let rest = file_name.strip_prefix('.')?.strip_suffix(TEMP_SUFFIX)?;
    let (rest, sequence) = rest.rsplit_once('.')?;
    let (name, pid) = rest.rsplit_once('.')?;
    (!name.is_empty() && digits(pid) && digits(sequence)).then_some(name)
}

/// Removes the temp files in `dir` that are older than `max_age`, and returns their count.
///
/// A crash between the create and the rename left them. A younger temp file belongs to a writer
/// that is still at work, for example in a second process. A file that the sweep cannot read or
/// remove stays for the next sweep. Only a folder that the sweep cannot list is an error.
pub fn remove_stale_temps(dir: &Path, max_age: Duration) -> io::Result<usize> {
    remove_stale_where(dir, max_age, |name| temp_target(name).is_some())
}

/// `remove_stale_temps` for the temp files of `file_name` only, so that a module removes its own
/// temp files and leaves those of another module in the same folder.
pub fn remove_stale_temps_of(dir: &Path, file_name: &str, max_age: Duration) -> io::Result<usize> {
    remove_stale_where(dir, max_age, |name| temp_target(name) == Some(file_name))
}

/// Removes the files in `dir` whose name passes `ours` and that are older than `max_age`, and
/// returns their count. The one sweep of the crate for the files that a crash left.
pub(crate) fn remove_stale_where(
    dir: &Path,
    max_age: Duration,
    ours: impl Fn(&str) -> bool,
) -> io::Result<usize> {
    let mut removed = 0;
    for entry in fs::read_dir(dir)?.flatten() {
        let is_temp = entry.file_name().to_str().is_some_and(&ours);
        let is_stale = || {
            entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age > max_age))
        };
        if is_temp && is_stale() && fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}
