//! Edits a text in the editor of the user: `$VISUAL`, then `$EDITOR`, then `nvim`.
//!
//! Ctrl-G in a text field opens it, as in Claude Code: a vim gets the text with the cursor at the
//! end in insert mode, another editor gets the file.
//!
//! `edit_text` does not touch the terminal. The editor needs the terminal for itself, so the
//! caller runs three steps: `terminal::Session::suspend`, then `edit_text`, then
//! `terminal::Session::resume`. The text goes through a temporary file with mode 0600, because a
//! note or a draft can hold private data. Each path out of `edit_text` erases that file,
//! apart from a failed exit of the editor after a change: then the file keeps the text, and the
//! error names its path.
//!
//! `edit_field` does these steps for one `TextField`: it gives `edit_text` to
//! `terminal::Session::lend_keeping`, puts the result into the field and makes the error text for
//! the status row.
//!
//! The caller must make sure of two more things while the editor runs:
//!
//! - No read of the crossterm event stream is pending. Its poll thread reads the terminal and
//!   takes the keys from the editor. Pause the reader before the edit and start it after it.
//! - Ctrl-C and Ctrl-\ do not stop the app. `suspend` ends the raw mode, so the terminal sends
//!   SIGINT and SIGQUIT to the app and the editor together. Some editors keep these signals on,
//!   for example `code --wait`. Without a handler, the signal ends the app before it erases the
//!   file. `system(3)` ignores the two signals in the parent for the same reason.

use std::{
    env,
    ffi::{OsStr, OsString},
    fmt,
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
    sync::atomic::{AtomicU64, Ordering},
};

use ratatui::{Terminal, backend::Backend};

use super::TextField;
use crate::{programs::find_on_path, terminal::LendError};

/// The editor when `$VISUAL` and `$EDITOR` are empty.
const FALLBACK_EDITOR: &str = "nvim";

/// A failed edit. The `Display` text goes to the status line of the app.
#[derive(Debug)]
pub enum EditorError {
    /// No `$VISUAL`, no `$EDITOR`, and no `nvim` in the path.
    NoEditor,
    /// The editor ended with a failure, so the text stays as it was.
    Failed(ExitStatus),
    /// The editor ended with a failure after a change of the text. The field keeps its text, and
    /// the file at the path keeps the changed text for the user.
    Kept(ExitStatus, PathBuf),
    /// The editor did not start.
    Start(io::Error),
    /// A write or a read of the temporary file failed.
    File(io::Error),
}

impl fmt::Display for EditorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoEditor => write!(
                f,
                "no editor found: set $VISUAL or $EDITOR, or install nvim"
            ),
            Self::Failed(status) => write!(f, "the editor exited with {status}"),
            Self::Kept(status, path) => write!(
                f,
                "the editor exited with {status}: your text is in {}",
                path.display()
            ),
            Self::Start(error) => write!(f, "the editor could not start: {error}"),
            Self::File(error) => write!(f, "the temporary file of the editor failed: {error}"),
        }
    }
}

impl std::error::Error for EditorError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Start(error) | Self::File(error) => Some(error),
            Self::NoEditor | Self::Failed(_) | Self::Kept(..) => None,
        }
    }
}

/// The result of the editor for one field, as `edit_text` returns it.
pub type Edited = Result<String, EditorError>;

/// What Ctrl-G did to a text field, so that the app can redraw and fill its status row.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FieldEdit {
    /// `true` when the field got the text of the editor.
    pub changed: bool,
    /// The text for the status row of the app, when the editor or the lend failed.
    pub error: Option<String>,
}

/// Lends the terminal to `edit` with the text of `field`, and puts the result into `field`.
///
/// `lend` is `Session::lend_keeping` in the run and a plain call in the tests. `edit` is
/// `edit_text` in the run and a fake in the tests. If the take-back of the terminal fails, the
/// field still gets the edited text. If the editor and the take-back both fail, the error of the
/// take-back goes to the status row.
pub fn edit_field<B: Backend>(
    terminal: &mut Terminal<B>,
    lend: impl FnOnce(&mut Terminal<B>, &mut dyn FnMut() -> Edited) -> Result<Edited, LendError<Edited>>,
    mut edit: impl FnMut(&str, bool) -> Edited,
    field: &mut TextField,
    multi_line: bool,
) -> FieldEdit {
    let text = field.text().to_owned();
    // A failed take-back of the terminal keeps the edited text in its error.
    let (edited, lent) = match lend(terminal, &mut || edit(&text, multi_line)) {
        Ok(edited) => (Some(edited), None),
        Err(LendError { error, value }) => (value, Some(error)),
    };
    let mut result = FieldEdit::default();
    match edited {
        Some(Ok(text)) => {
            field.set_text(text);
            result.changed = true;
        }
        Some(Err(error)) => result.error = Some(format!("editor failed: {error}")),
        // The terminal did not let go, so the editor did not start.
        None => {}
    }
    if let Some(error) = lent {
        result.error = Some(format!("editor failed: {error}"));
    }
    result
}

/// Opens `text` in the editor of the user and returns the edited text. If `multi_line` is
/// `false`, the lines of the result join with one space.
pub fn edit_text(text: &str, multi_line: bool) -> Result<String, EditorError> {
    let command = editor_command(|name| env::var_os(name)).unwrap_or_default();
    edit_text_with(&command, text, multi_line)
}

/// Finds the editor command from the variables that `variable` reads: `$VISUAL`, then `$EDITOR`,
/// then `nvim` from `$PATH`.
///
/// The caller gives the lookup, so that a test does not change the environment of the process.
pub(crate) fn editor_command(variable: impl Fn(&str) -> Option<OsString>) -> Option<String> {
    ["VISUAL", "EDITOR"]
        .into_iter()
        .filter_map(|name| variable(name)?.into_string().ok())
        .find(|command| !command.trim().is_empty())
        .or_else(|| {
            variable("PATH")
                .filter(|path| find_on_path(FALLBACK_EDITOR, Some(path)).is_some())
                .map(|_| FALLBACK_EDITOR.to_owned())
        })
}

/// Opens `text` with the editor `command` and returns the edited text.
///
/// The shell runs the command as git does, `sh -c '<command> "$@"'`, so that a quoted path, a
/// `~` and arguments such as `code --wait` work. A vim as the first word gets the
/// `insert_mode_arguments`, so the cursor sits at the end of the text in insert mode. An empty
/// command gives `EditorError::NoEditor`. The caller gives the command, so that a test can use a
/// fake editor.
pub(crate) fn edit_text_with(
    command: &str,
    text: &str,
    multi_line: bool,
) -> Result<String, EditorError> {
    let program = command
        .split_whitespace()
        .next()
        .ok_or(EditorError::NoEditor)?;
    let file = TemporaryFile::create(text).map_err(EditorError::File)?;
    let status = Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("{command} \"$@\""))
        .arg(program)
        .args(insert_mode_arguments(program.trim_matches(['"', '\''])))
        .arg(&file.path)
        .status()
        .map_err(EditorError::Start)?;
    // The shell gives 127 for a program that it does not find and 126 for one that it cannot
    // run.
    if matches!(status.code(), Some(126 | 127)) {
        return Err(EditorError::Start(io::Error::new(
            io::ErrorKind::NotFound,
            format!("the shell cannot run `{command}` ({status})"),
        )));
    }
    if !status.success() {
        // A changed text stays in its file, so that a `:cq` in vim does not lose it.
        let changed = fs::read(&file.path).is_ok_and(|edited| edited != text.as_bytes());
        return Err(if changed {
            EditorError::Kept(status, file.keep())
        } else {
            EditorError::Failed(status)
        });
    }
    let edited = fs::read(&file.path).map_err(EditorError::File)?;
    Ok(finish_text(&utf8_or_latin1(&edited), multi_line))
}

/// Reads `bytes` as UTF-8 and each byte that is not UTF-8 as Latin-1. A Latin-1 save keeps each
/// character, as `Grüße`, unless two of its bytes form UTF-8, as `Ã©`. A UTF-8 text with one
/// stray byte keeps its other characters, and no byte goes.
fn utf8_or_latin1(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        text.push_str(chunk.valid());
        text.extend(chunk.invalid().iter().copied().map(char::from));
    }
    text
}

/// The arguments that put a vim at the end of the text in insert mode: the last line, then
/// `startinsert!`, which appends after the last character. A GUI vim also gets `-f`, so that it
/// stays in the foreground until the user closes the file. Another editor gets none.
pub(crate) fn insert_mode_arguments(program: &str) -> &'static [&'static str] {
    let name = Path::new(program)
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or(program);
    match name {
        "vim" | "nvim" | "vi" => &["+", "+startinsert!"],
        "gvim" | "mvim" => &["-f", "+", "+startinsert!"],
        _ => &[],
    }
}

/// Removes the final line break that editors add, and joins the lines of a one-line field. A
/// one-line field trims each line and skips empty lines, so that the lines join with one space.
pub(crate) fn finish_text(edited: &str, multi_line: bool) -> String {
    if multi_line {
        return edited.trim_end_matches(['\n', '\r']).to_owned();
    }
    edited
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A file only for the owner. Its drop erases it, so that no path out of an edit leaves it,
/// apart from `keep`.
struct TemporaryFile {
    path: PathBuf,
}

/// Makes each file name of this process unique.
static FILE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

impl TemporaryFile {
    /// Writes `text` to a new file that only the owner can read and write. The name carries the
    /// process id and a sequence, so two edits never share a file.
    fn create(text: &str) -> io::Result<Self> {
        let (path, mut file) = Self::open_new()?;
        let temporary = Self { path };
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        Ok(temporary)
    }

    /// Gives the path and keeps the file, so that the user can take the text from it.
    fn keep(mut self) -> PathBuf {
        std::mem::take(&mut self.path)
    }

    /// Creates the file. A name that exists (a leftover of a killed process with the same id)
    /// makes the next sequence number try again, up to 16 opens.
    fn open_new() -> io::Result<(PathBuf, fs::File)> {
        let mut tries = 0;
        loop {
            let sequence = FILE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = env::temp_dir().join(format!(
                "{}-edit-{}-{sequence}.txt",
                crate::text_field::editor_app_name(),
                std::process::id()
            ));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
            {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists && tries < 15 => {
                    tries += 1;
                }
                opened => return opened.map(|file| (path, file)),
            }
        }
    }
}

impl Drop for TemporaryFile {
    #[expect(
        clippy::let_underscore_must_use,
        reason = "a drop cannot return an error, and the edit result matters more to the caller"
    )]
    fn drop(&mut self) {
        // `keep` leaves an empty path.
        if !self.path.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests;
