//! An external file picker such as yazi. The app lends the terminal to it, and the module gives
//! the chosen paths back.
//!
//! The app keeps the lend of the terminal, the draw after it, the chooser file name and the start
//! directory. The module only builds the command, runs it and reads the chooser file.

use std::error::Error;
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

use super::find_on_path;

#[cfg(test)]
mod tests;

/// Why a picker run gave no paths, so that the app can show the text in its status row.
#[derive(Debug)]
pub enum PickError {
    /// The command has no program.
    Empty,
    /// The program could not start.
    Start {
        /// The program as the app wrote it.
        program: String,
        /// The error of the system.
        source: io::Error,
    },
    /// The program exited with an error.
    Exit {
        /// The program as the app wrote it.
        program: String,
        /// The exit status.
        status: ExitStatus,
    },
    /// The chooser file exists, but the module could not read it.
    Read(io::Error),
}

/// The file name of `program`, so that a status row does not show a long path.
fn name_of(program: &str) -> &str {
    Path::new(program)
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or(program)
}

impl fmt::Display for PickError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("empty picker command"),
            Self::Start { program, source } => {
                write!(f, "{} could not start: {source}", name_of(program))
            }
            Self::Exit { program, status } => {
                write!(f, "{} exited with {status}", name_of(program))
            }
            Self::Read(source) => write!(f, "could not read the chosen paths: {source}"),
        }
    }
}

/// No `source`: the text already holds the io error, so a printed chain names it once.
impl Error for PickError {}

/// The yazi command for the `auto` setting of an app, so that the app needs no yazi name.
///
/// The result is `None` when `path` holds no yazi. `{out}` and `{dir}` stay unfilled.
pub fn yazi_command(path: Option<&OsStr>) -> Option<Vec<String>> {
    find_on_path("yazi", path).map(|yazi| {
        vec![
            yazi.display().to_string(),
            "--chooser-file={out}".to_owned(),
            "{dir}".to_owned(),
        ]
    })
}

/// The arguments of a command string, split on white space, so that an app can read its config.
pub fn split_command(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

/// `command` with `{out}` and `{dir}` replaced in each argument, so that the picker gets real paths.
pub(crate) fn fill(command: &[String], out: &Path, dir: &Path) -> Vec<String> {
    command
        .iter()
        .map(|arg| {
            arg.replace("{out}", &out.to_string_lossy())
                .replace("{dir}", &dir.to_string_lossy())
        })
        .collect()
}

/// The paths of a chooser file, one for each line that is not empty, in the order of the file.
///
/// The lines are bytes, because a unix file name does not have to be UTF-8.
pub(crate) fn chosen(contents: &[u8]) -> Vec<PathBuf> {
    contents
        .split(|&byte| byte == b'\n')
        // Only a CR goes: a file name can end with a space.
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .filter(|line| !line.is_empty())
        .map(|line| PathBuf::from(OsStr::from_bytes(line)))
        .collect()
}

/// Runs `command` with the terminal of the app, waits, and gives the paths that the user chose.
///
/// The module removes an old `out` before the run and removes `out` after the read. When the
/// program writes no `out`, the user chose nothing, and the result is an empty `Vec`.
pub fn pick(command: &[String], out: &Path, dir: &Path) -> Result<Vec<PathBuf>, PickError> {
    let filled = fill(command, out, dir);
    let (program, args) = filled.split_first().ok_or(PickError::Empty)?;
    clear(out);
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|source| PickError::Start {
            program: program.clone(),
            source,
        })?;
    if !status.success() {
        clear(out);
        return Err(PickError::Exit {
            program: program.clone(),
            status,
        });
    }
    let contents = match fs::read(out) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            clear(out);
            return Err(PickError::Read(error));
        }
    };
    clear(out);
    Ok(chosen(&contents))
}

/// Removes the chooser file. A missing file is fine: the goal is that no old choice stays.
fn clear(out: &Path) {
    drop(fs::remove_file(out));
}
