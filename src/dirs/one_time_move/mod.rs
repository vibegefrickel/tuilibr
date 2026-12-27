//! The one-time move of a folder or a file to a new place, for an app that changes where it keeps
//! its files.
//!
//! On one volume, one rename moves the entry. Across two volumes, the move copies the entry,
//! writes the copy to the disk, compares it and then removes the old entry. The function returns
//! what it did, and the app logs it.

use std::fs::{self, FileType};
use std::io::{self, Read as _};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

#[cfg(test)]
mod tests;

/// The end of the name of the part copy beside the new place.
const PART_SUFFIX: &str = ".part";

/// What `move_once_with` found and did, so that the app can log the step.
#[derive(Debug)]
pub enum Moved {
    /// Nothing is at the old place, so nothing moved.
    NoOld,
    /// An entry (also a link that points nowhere) is at the new place. It wins, and the old
    /// entry stays.
    NewExists,
    /// One rename moved the old entry to the new place.
    Renamed,
    /// The old entry is on another volume. The new place holds a copy that the compare found
    /// equal. The old entry went.
    Copied,
    /// The new place holds a copy that the compare found equal, but the removal of the old entry
    /// failed with this error. The app tells the user to remove the old entry.
    CopiedOldStays(io::Error),
}

/// Moves the folder or the file `old` to `new` one time, so that an app can change where it keeps
/// its files.
///
/// Nothing at `old` gives `NoOld`. An entry at `new` gives `NewExists`, also a link that points
/// nowhere, and `old` stays. Else the parent of `new` comes first. A link `old` with a relative
/// target in another folder becomes a new link with the target from the folder of `old`, so it
/// points to the same entry. A link inside a moved folder keeps its target. Else one rename.
/// Across two volumes, a copy goes to `.<name>.part` beside `new` and keeps the modes, the file
/// times and the links. A socket or a FIFO in a folder stays behind. Each copied file goes to the disk before
/// the compare. After the compare, the part copy becomes `new`, and only then does `old` go. A
/// failed copy removes the part copy, also a folder without write access in it, and leaves `old`
/// as it was. A part copy of an earlier run that stopped goes first.
///
/// Only one process at a time must move to `new`. If the app needs a lock for that, the app holds
/// it.
///
/// The caller gives the rename, so that a test can act as two volumes. A rename that fails with
/// `ErrorKind::CrossesDevices` makes the copy. The copy and the rename of the part copy use
/// `std::fs`.
pub fn move_once_with(
    old: &Path,
    new: &Path,
    rename: impl Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<Moved> {
    if !is_present(old)? {
        return Ok(Moved::NoOld);
    }
    if is_present(new)? {
        return Ok(Moved::NewExists);
    }
    let present = present_folder_above(new);
    if let Some(parent) = new.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|error| context(&error, &format!("cannot create {}", parent.display())))?;
    }
    if let Some(target) = moved_link_target(old, new)? {
        std::os::unix::fs::symlink(&target, new)
            .map_err(|error| context(&error, &format!("cannot create {}", new.display())))?;
        return Ok(match remove_entry(old) {
            Ok(()) => Moved::Renamed,
            Err(error) => Moved::CopiedOldStays(error),
        });
    }
    match rename(old, new) {
        Ok(()) => return Ok(Moved::Renamed),
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {}
        Err(error) => {
            return Err(context(
                &error,
                &format!("cannot rename {} to {}", old.display(), new.display()),
            ));
        }
    }
    copy_into_place(old, new, &present)?;
    Ok(match remove_entry(old) {
        Ok(()) => Moved::Copied,
        Err(error) => Moved::CopiedOldStays(error),
    })
}

/// The target for a link at `new` when `old` is a link with a relative target in another folder.
/// The target then starts at the folder of `old`, so the moved link points to the same entry.
fn moved_link_target(old: &Path, new: &Path) -> io::Result<Option<PathBuf>> {
    if !fs::symlink_metadata(old)?.file_type().is_symlink() || old.parent() == new.parent() {
        return Ok(None);
    }
    let target = fs::read_link(old)?;
    if target.is_absolute() {
        return Ok(None);
    }
    // A relative `old` starts at the working folder, so its folder must be absolute first.
    Ok(std::path::absolute(old)?
        .parent()
        .map(|folder| folder.join(target)))
}

/// Whether an entry is at `path`, without a follow of a link. An error other than `NotFound` is
/// an error, because the move must not guess.
fn is_present(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(context(&error, &format!("cannot read {}", path.display()))),
    }
}

/// Copies `old` to the part copy beside `new`, compares the two and renames the part copy to
/// `new`. After the rename, the folders of `folders_to_sync` go to the disk where the volume can
/// do that, so that a crash after the removal of `old` finds `new`. A failed copy, compare or rename
/// removes the part copy, never `old`.
fn copy_into_place(old: &Path, new: &Path, present: &Path) -> io::Result<()> {
    let part = part_path(new)?;
    remove_part(&part)
        .map_err(|error| context(&error, &format!("cannot remove {}", part.display())))?;
    let copied = copy_and_compare(old, &part).and_then(|()| {
        fs::rename(&part, new).map_err(|error| {
            context(
                &error,
                &format!("cannot rename {} to {}", part.display(), new.display()),
            )
        })?;
        // Each file is on the disk already. A volume without a folder sync (SMB, exFAT) must not
        // fail a move that is complete.
        for folder in folders_to_sync(new, present) {
            #[expect(
                clippy::let_underscore_must_use,
                reason = "the copy is complete at `new`, and the folder sync only narrows a crash window"
            )]
            let _ = fs::File::open(folder).and_then(|folder| folder.sync_all());
        }
        Ok(())
    });
    if copied.is_err() {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "the error of the copy matters more, and the next move removes a part copy that stays"
        )]
        let _ = remove_part(&part);
    }
    copied
}

/// The first folder above `new` that is there, before the move makes the folders between.
fn present_folder_above(new: &Path) -> PathBuf {
    new.ancestors()
        .skip(1)
        .map(dot_if_empty)
        .find(|folder| folder.exists())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf()
}

/// The folders that get a new name from the move, so that each name stays after a crash: the
/// folder of `new`, each folder that the move made above it, and `present`, the first folder
/// above `new` that was there before.
fn folders_to_sync<'a>(new: &'a Path, present: &'a Path) -> Vec<&'a Path> {
    let mut folders: Vec<&Path> = new
        .ancestors()
        .skip(1)
        .map(dot_if_empty)
        .take_while(|folder| *folder != present)
        .collect();
    folders.push(present);
    folders
}

/// `.` for the empty parent of a relative path.
fn dot_if_empty(path: &Path) -> &Path {
    if path.as_os_str().is_empty() {
        Path::new(".")
    } else {
        path
    }
}

/// The part copy of a move to `new`: `.<name>.part` in the same folder.
fn part_path(new: &Path) -> io::Result<PathBuf> {
    crate::files::sibling_path(new, PART_SUFFIX)
}

/// Copies `old` to `part` and compares the two. Only a folder, a file or a link can move.
fn copy_and_compare(old: &Path, part: &Path) -> io::Result<()> {
    let kind = fs::symlink_metadata(old)?.file_type();
    if !(kind.is_dir() || kind.is_file() || kind.is_symlink()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a folder, a file or a link", old.display()),
        ));
    }
    copy_entry(old, part, kind).map_err(|error| {
        context(
            &error,
            &format!("cannot copy {} to {}", old.display(), part.display()),
        )
    })?;
    same_entry(old, part, kind)
}

/// Copies one entry of the kind `kind`. A socket or a FIFO stays behind: its program makes it
/// again.
fn copy_entry(from: &Path, to: &Path, kind: FileType) -> io::Result<()> {
    if kind.is_dir() {
        copy_tree(from, to)
    } else if kind.is_symlink() {
        std::os::unix::fs::symlink(fs::read_link(from)?, to)
    } else if kind.is_file() {
        copy_file(from, to)
    } else {
        Ok(())
    }
}

/// Copies the folder `from` to `to` with its mode and all its entries.
fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        copy_entry(
            &entry.path(),
            &to.join(entry.file_name()),
            entry.file_type()?,
        )?;
    }
    // The mode comes last, so that a folder without write access still gets its entries.
    fs::set_permissions(to, fs::symlink_metadata(from)?.permissions())
}

/// Copies one file with its mode and its times, and writes it to the disk. A cache trim of an app
/// reads the times. The compare then reads the bytes on the disk, and the old file can go.
fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    fs::copy(from, to)?;
    let metadata = fs::metadata(from)?;
    let times = fs::FileTimes::new()
        .set_accessed(metadata.accessed()?)
        .set_modified(metadata.modified()?);
    let file = fs::File::open(to)?;
    file.set_times(times)?;
    file.sync_all()
}

/// Whether the copy `to` of the entry `from` has the same kind, the same mode, the same bytes and
/// the same link targets. A difference is an `InvalidData` error that names the entry.
fn same_entry(from: &Path, to: &Path, kind: FileType) -> io::Result<()> {
    if kind.is_dir() {
        same_tree(from, to)
    } else if kind.is_symlink() {
        if fs::read_link(from)? == fs::read_link(to)? {
            Ok(())
        } else {
            Err(differs(from, "the link target"))
        }
    } else if kind.is_file() {
        if same_file(from, to)? {
            Ok(())
        } else {
            Err(differs(from, "the size, the mode or the bytes"))
        }
    } else {
        Ok(())
    }
}

/// `same_entry` for a folder and each entry in it.
fn same_tree(from: &Path, to: &Path) -> io::Result<()> {
    let copy = fs::symlink_metadata(to)?;
    if !copy.is_dir() || fs::symlink_metadata(from)?.permissions() != copy.permissions() {
        return Err(differs(from, "the kind or the mode"));
    }
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        same_entry(
            &entry.path(),
            &to.join(entry.file_name()),
            entry.file_type()?,
        )?;
    }
    Ok(())
}

/// The error for a copy that differs from the entry `path` in `what`.
fn differs(path: &Path, what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("the copy of {} differs: {what}", path.display()),
    )
}

/// Whether the files `a` and `b` have the same mode and the same bytes.
fn same_file(a: &Path, b: &Path) -> io::Result<bool> {
    let (metadata_a, metadata_b) = (fs::symlink_metadata(a)?, fs::symlink_metadata(b)?);
    if !metadata_b.is_file()
        || metadata_a.len() != metadata_b.len()
        || metadata_a.permissions() != metadata_b.permissions()
    {
        return Ok(false);
    }
    let (mut file_a, mut file_b) = (fs::File::open(a)?, fs::File::open(b)?);
    let (mut buffer_a, mut buffer_b) = (vec![0; 1 << 16], vec![0; 1 << 16]);
    loop {
        let read_a = fill(&mut file_a, &mut buffer_a)?;
        let read_b = fill(&mut file_b, &mut buffer_b)?;
        if buffer_a.get(..read_a) != buffer_b.get(..read_b) {
            return Ok(false);
        }
        if read_a == 0 {
            return Ok(true);
        }
    }
}

/// Reads until `buffer` is full or the file ends, and returns the number of bytes.
fn fill(file: &mut fs::File, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while let Some(rest) = buffer.get_mut(filled..).filter(|rest| !rest.is_empty()) {
        match file.read(rest)? {
            0 => break,
            count => filled += count,
        }
    }
    Ok(filled)
}

/// Removes the part copy at `part`. A copied folder without write access gets it back first, so
/// that the removal can empty it.
fn remove_part(part: &Path) -> io::Result<()> {
    open_folders(part)?;
    remove_entry(part)
}

/// Gives the owner full access to the folder at `path` and to each folder in it. A link or a
/// file stays as it is. Nothing at `path` is no error.
fn open_folders(path: &Path) -> io::Result<()> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => metadata,
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let mut permissions = metadata.permissions();
    permissions.set_mode(permissions.mode() | 0o700);
    fs::set_permissions(path, permissions)?;
    for entry in fs::read_dir(path)? {
        open_folders(&entry?.path())?;
    }
    Ok(())
}

/// Removes the folder, the file or the link at `path`. Nothing at `path` is no error.
fn remove_entry(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// `error` with the same kind and `text` before its text, so that the log names the path.
fn context(error: &io::Error, text: &str) -> io::Error {
    io::Error::new(error.kind(), format!("{text}: {error}"))
}
