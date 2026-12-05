//! The command line (`:name`) of an app: a table of the commands, the parser and Tab completion.
//!
//! The app keeps its command type, the text field, the draw in the omnibox and the actions. The
//! table also feeds the `:help` list of the app.

use std::fmt;

/// One command of the table, so that the parser, the completion and `:help` read one list.
#[derive(Debug, Clone, Copy)]
pub struct CommandSpec<'a, T> {
    /// The name after the `:`, for example `delete`.
    pub name: &'a str,
    /// One line for `:help`.
    pub about: &'a str,
    /// The command asks a question before it runs, so `!` after the name skips the question.
    pub asks: bool,
    /// The command takes the text after the name, for example `:rename new name`.
    pub takes_args: bool,
    /// The value of the app for this command.
    pub command: T,
}

/// A typed line, understood.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedCommand<'l, T> {
    /// The value of the app from the table.
    pub command: T,
    /// The name ends with `!`: the command runs without its question.
    pub bang: bool,
    /// The text after the name, trimmed. It is empty for a command without arguments.
    pub args: &'l str,
}

/// Why a typed line runs no command. The status row of the app shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandError {
    /// No command has this name, or a command without arguments got text after its name.
    Unknown(String),
    /// A `!` after a command that asks nothing.
    NoBang(String),
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(text) => write!(f, "unknown command: {text}"),
            Self::NoBang(name) => write!(f, "no ! for :{name}"),
        }
    }
}

/// Parses the typed line without its `:`. Returns `Ok(None)` for a blank line.
///
/// # Errors
///
/// [`CommandError::Unknown`] if no command of the table has the name, or if a command without
/// arguments gets text after its name. [`CommandError::NoBang`] for a `!` after a command that
/// asks nothing.
pub fn parse_command<'l, T: Copy>(
    table: &[CommandSpec<'_, T>],
    line: &'l str,
) -> Result<Option<ParsedCommand<'l, T>>, CommandError> {
    let text = line.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let (head, args) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let args = args.trim();
    let (name, bang) = head
        .strip_suffix('!')
        .map_or((head, false), |name| (name, true));
    let Some(spec) = table.iter().find(|spec| spec.name == name) else {
        return Err(CommandError::Unknown(text.to_owned()));
    };
    if !args.is_empty() && !spec.takes_args {
        return Err(CommandError::Unknown(text.to_owned()));
    }
    if bang && !spec.asks {
        return Err(CommandError::NoBang(name.to_owned()));
    }
    Ok(Some(ParsedCommand {
        command: spec.command,
        bang,
        args,
    }))
}

/// Tab on the typed text: the text completed as far as the matching names agree, and the names
/// when more than one name matches. A text with a `!` or a space is past the name and stays.
pub fn complete_command<'a, T>(table: &[CommandSpec<'a, T>], text: &str) -> (String, Vec<&'a str>) {
    let names = command_candidates(table, text);
    match names[..] {
        [] => (text.to_owned(), Vec::new()),
        [one] => (one.to_owned(), Vec::new()),
        _ => (common_prefix(&names).to_owned(), names),
    }
}

/// The names that start with the typed text, in table order, for the live hint while the user
/// types. A text with a `!` or a space is past the name and gives no names.
pub fn command_candidates<'a, T>(table: &[CommandSpec<'a, T>], text: &str) -> Vec<&'a str> {
    if text.contains(['!', ' ']) {
        return Vec::new();
    }
    table
        .iter()
        .map(|spec| spec.name)
        .filter(|name| name.starts_with(text))
        .collect()
}

/// The longest start that all names share, at a character boundary.
fn common_prefix<'a>(names: &[&'a str]) -> &'a str {
    let Some((first, rest)) = names.split_first() else {
        return "";
    };
    let end = first
        .char_indices()
        .map(|(at, c)| at + c.len_utf8())
        .take_while(|&end| rest.iter().all(|name| name.get(..end) == first.get(..end)))
        .last()
        .unwrap_or(0);
    first.get(..end).unwrap_or("")
}
