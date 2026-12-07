//! The name of the app in the files, the threads and the variables of the module.
//!
//! The app sets its name one time at start. Thus two apps never share a cache key or a temp file
//! name.

use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

/// The name that the app set, or none before the set.
static APP_NAME: OnceLock<&'static str> = OnceLock::new();

/// The name before an app sets one: the tests of the module and an app that forgot the call.
const DEFAULT_APP_NAME: &str = "tuilibr";

/// Sets the name of the app for the cache key, the thread names and the temp files. Call it as
/// the first line of `main`, with `env!("CARGO_PKG_NAME")`. A second call changes nothing.
pub fn set_app_name(name: &'static str) {
    #[expect(
        clippy::let_underscore_must_use,
        reason = "a second call keeps the first name on purpose"
    )]
    let _ = APP_NAME.set(name);
}

/// The name of the app, `tuilibr` before the set.
pub fn app_name() -> &'static str {
    APP_NAME.get().copied().unwrap_or(DEFAULT_APP_NAME)
}

/// Removes the temp files in `dir` whose name starts with `prefix` and ends with `suffix` and that
/// are older than `max_age`. A quit or a crash can leave such a file: a sips TIFF of a decode, or
/// a Kitty pixel file that the terminal did not read.
pub(crate) fn remove_stale_files(dir: &Path, prefix: &str, suffix: &str, max_age: Duration) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let ours = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(prefix) && name.ends_with(suffix));
        let stale = || {
            entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age > max_age))
        };
        if ours && stale() {
            #[expect(
                clippy::let_underscore_must_use,
                reason = "a file that stays goes with the sweep of the next run"
            )]
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The environment variable of the real-file test `name`: `<APP>_TEST_JPEG` for `JPEG`, with the
/// app name in upper case.
#[cfg(any(test, feature = "test-support"))]
pub fn test_variable(name: &str) -> String {
    format!("{}_TEST_{name}", app_name().to_ascii_uppercase())
}

/// The file of the real-file test `name`. Without the variable, the test skips with a note.
#[cfg(any(test, feature = "test-support"))]
pub fn test_file(name: &str) -> Option<std::path::PathBuf> {
    crate::pictures::decode::real_test_file(&test_variable(name))
}

#[cfg(test)]
mod tests {
    use super::{app_name, remove_stale_files, test_file, test_variable};
    use std::time::{Duration, SystemTime};

    #[test]
    fn real_file_variables_carry_the_app_name() {
        let prefix = app_name().to_ascii_uppercase();
        assert_eq!(test_variable("JPEG"), format!("{prefix}_TEST_JPEG"));
        assert_eq!(test_file("UNSET_IN_ANY_RUN"), None);
    }

    #[test]
    fn the_sweep_removes_only_the_old_files_of_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let old = SystemTime::now() - Duration::from_secs(3600);
        for name in [
            "app-sips-old.tiff",
            "app-sips-new.tiff",
            "other-sips-old.tiff",
            "app-sips-old.png",
        ] {
            let file = std::fs::File::create(dir.path().join(name)).unwrap();
            if name.contains("old") {
                file.set_modified(old).unwrap();
            }
        }
        remove_stale_files(dir.path(), "app-sips-", ".tiff", Duration::from_secs(600));
        let mut left: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [
                "app-sips-new.tiff",
                "app-sips-old.png",
                "other-sips-old.tiff"
            ]
        );
    }
}
