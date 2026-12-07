//! The folders of an app under the XDG base folders, also on macOS: `~/.config/<app>`,
//! `~/.cache/<app>`, `~/.local/state/<app>` and `~/.local/share/<app>`.
//!
//! The files then sit next to the dotfiles of the user. An `XDG_*_HOME` value that is empty or
//! relative counts as unset, as the XDG specification says. An app can name a root variable, for
//! example `APP_HOME`: its value puts the four folders below one root, for a test or a second
//! profile. The lookup of the variables is an argument, so a test never changes the environment
//! of the process. `in_one_folder` puts the cache, the state and the data in one folder, for an
//! app with one override variable for its data.
//!
//! `move_once_with` moves an old folder or file of an app to its new place one time: one rename
//! on one volume, else a copy, a compare and a delete. It returns `Moved`, and the app logs the
//! step.
//! The app keeps its own policy: the lock, the stop of a daemon, the backup and the rewrite of
//! stored paths.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(unix)]
mod one_time_move;
#[cfg(test)]
mod tests;

#[cfg(unix)]
pub use one_time_move::{Moved, move_once_with};

/// The folders of one app. The app adds its file names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppDirs {
    /// The home folder, for a `~` in a config value.
    pub home: PathBuf,
    /// The config files that the user edits.
    pub config: PathBuf,
    /// The copies of data that the app can fetch or compute again.
    pub cache: PathBuf,
    /// The state that survives a restart: the log, the view, the history.
    pub state: PathBuf,
    /// The data that the app cannot fetch again: accounts, keys, a database.
    pub data: PathBuf,
}

impl AppDirs {
    /// The folders of the app `name` from the variables of the process. With `root_variable`, a
    /// value of that variable puts the folders below one root.
    pub fn from_env(name: &str, root_variable: Option<&str>) -> io::Result<Self> {
        Self::from_vars(name, root_variable, |variable| std::env::var_os(variable))
    }

    /// `from_env` with the variables of `lookup`, so that a test needs no environment.
    ///
    /// A non-empty value of `root_variable` gives `<root>/config`, `<root>/cache`,
    /// `<root>/state` and `<root>/data`, without the name of the app. Else each folder is
    /// `$XDG_<KIND>_HOME` or its fallback below `HOME` (`.config`, `.cache`, `.local/state`,
    /// `.local/share`), with the name of the app added. An empty or relative XDG value counts as
    /// unset. An empty `HOME` is an error, because every fallback sits below it. A relative
    /// `HOME` or a relative value of `root_variable` is an error, because the folders then move
    /// with the working folder.
    pub fn from_vars(
        name: &str,
        root_variable: Option<&str>,
        lookup: impl Fn(&str) -> Option<OsString>,
    ) -> io::Result<Self> {
        let home = lookup("HOME")
            .filter(|home| !home.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set or empty"))?;
        if !home.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "HOME is not an absolute path",
            ));
        }
        let root = root_variable
            .and_then(|variable| Some((variable, lookup(variable)?)))
            .filter(|(_, root)| !root.is_empty());
        if let Some((variable, root)) = root {
            if !Path::new(&root).is_absolute() {
                // A relative root moves with the working folder, and the fallback is the data
                // of the user, not the separate root that the variable asks for.
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{variable} is not an absolute path"),
                ));
            }
            return Ok(Self::below(Path::new(&root), home));
        }
        let base = |variable: &str, fallback: &str| {
            lookup(variable)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .unwrap_or_else(|| home.join(fallback))
                .join(name)
        };
        Ok(Self {
            config: base("XDG_CONFIG_HOME", ".config"),
            cache: base("XDG_CACHE_HOME", ".cache"),
            state: base("XDG_STATE_HOME", ".local/state"),
            data: base("XDG_DATA_HOME", ".local/share"),
            home,
        })
    }

    /// The four folders below one `root`, for a test or a second profile.
    pub fn below(root: &Path, home: PathBuf) -> Self {
        Self {
            home,
            config: root.join("config"),
            cache: root.join("cache"),
            state: root.join("state"),
            data: root.join("data"),
        }
    }

    /// These folders with the cache, the state and the data in the one `folder`, for an app with
    /// one override variable for all its files except the config.
    ///
    /// The config folder and the home folder stay. The method applies after `root_variable`, so
    /// the one folder wins over the root for these three folders.
    #[must_use]
    pub fn in_one_folder(self, folder: &Path) -> Self {
        Self {
            cache: folder.to_path_buf(),
            state: folder.to_path_buf(),
            data: folder.to_path_buf(),
            ..self
        }
    }
}

/// `path` with a leading `~` as `home`, for a path in a config file. `~user` and every other path
/// stay as they are.
pub fn expand_home(home: &Path, path: &Path) -> PathBuf {
    path.strip_prefix("~")
        .map_or_else(|_| path.to_path_buf(), |rest| home.join(rest))
}
