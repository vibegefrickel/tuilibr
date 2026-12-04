//! The tests use shell scripts in a temp folder. No test starts yazi.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use super::{PickError, chosen, fill, pick, split_command, yazi_command};

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn strings(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_owned()).collect()
}

fn files_in(dir: &Path) -> usize {
    fs::read_dir(dir).unwrap().count()
}

#[test]
fn fill_replaces_both_placeholders_or_none() {
    let command = strings(&["p", "--out={out}", "{dir}", "{dir}/{out}", "plain"]);
    let filled = fill(&command, Path::new("/o"), Path::new("/d"));
    assert_eq!(filled, strings(&["p", "--out=/o", "/d", "/d//o", "plain"]));
    assert_eq!(
        fill(&strings(&["a", "b"]), Path::new("/o"), Path::new("/d")),
        strings(&["a", "b"])
    );
}

#[test]
fn chosen_skips_empty_lines_and_keeps_end_spaces() {
    let paths = chosen(b"/a b\n\n/c  \r\n/d\r\n");
    assert_eq!(paths, [PathBuf::from("/a b"), "/c  ".into(), "/d".into()]);
    assert!(chosen(b"").is_empty());
}

#[test]
fn chosen_keeps_a_file_name_that_is_not_utf8() {
    let paths = chosen(b"/x\xff\n/b");
    assert_eq!(
        paths,
        [PathBuf::from(OsStr::from_bytes(b"/x\xff")), "/b".into()]
    );
}

#[test]
fn split_command_splits_on_white_space() {
    assert_eq!(split_command("  a  b\tc "), strings(&["a", "b", "c"]));
}

#[test]
fn yazi_command_needs_yazi_on_the_path() {
    let with = tempfile::tempdir().unwrap();
    let without = tempfile::tempdir().unwrap();
    let yazi = script(with.path(), "yazi", "exit 0");
    let path = OsString::from(with.path());
    assert_eq!(
        yazi_command(Some(&path)),
        Some(vec![
            yazi.display().to_string(),
            "--chooser-file={out}".to_owned(),
            "{dir}".to_owned(),
        ])
    );
    assert_eq!(yazi_command(Some(&OsString::from(without.path()))), None);
    assert_eq!(yazi_command(None), None);
}

#[test]
fn pick_returns_the_paths_and_removes_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    fs::write(&out, "/stale\n").unwrap();
    let command = strings(&["sh", "-c", "printf '/a\\n/b c\\n' > \"$0\"", "{out}"]);
    let paths = pick(&command, &out, dir.path()).unwrap();
    assert_eq!(paths, [PathBuf::from("/a"), "/b c".into()]);
    assert_eq!(files_in(dir.path()), 0);
}

#[test]
fn pick_without_a_file_is_an_empty_choice() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    fs::write(&out, "/stale\n").unwrap();
    assert_eq!(
        pick(&strings(&["true"]), &out, dir.path()).unwrap(),
        Vec::<PathBuf>::new()
    );
    assert_eq!(files_in(dir.path()), 0);
}

#[test]
fn pick_names_the_program_by_file_name_on_an_exit_error() {
    let dir = tempfile::tempdir().unwrap();
    let yazi = script(dir.path(), "yazi", "exit 1");
    let out = dir.path().join("out");
    fs::write(&out, "/stale\n").unwrap();
    let command = vec![yazi.display().to_string()];
    let error = pick(&command, &out, dir.path()).unwrap_err();
    assert!(matches!(error, PickError::Exit { .. }));
    assert_eq!(files_in(dir.path()), 1);
    assert_eq!(error.to_string(), "yazi exited with exit status: 1");
}

#[test]
fn pick_keeps_the_io_error_of_a_missing_program() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("yazi");
    let command = vec![missing.display().to_string()];
    let error = pick(&command, &dir.path().join("out"), dir.path()).unwrap_err();
    assert_eq!(
        error.to_string(),
        "yazi could not start: No such file or directory (os error 2)"
    );
    let mut chain = error.to_string();
    let mut next = std::error::Error::source(&error);
    while let Some(source) = next {
        chain = format!("{chain}: {source}");
        next = source.source();
    }
    assert_eq!(chain.matches("os error 2").count(), 1);
}

#[test]
fn pick_rejects_an_empty_command() {
    let dir = tempfile::tempdir().unwrap();
    let error = pick(&[], &dir.path().join("out"), dir.path()).unwrap_err();
    assert_eq!(error.to_string(), "empty picker command");
}

#[test]
fn pick_reports_an_unreadable_chooser_file() {
    let dir = tempfile::tempdir().unwrap();
    let command = strings(&["sh", "-c", "mkdir \"$0\"", "{out}"]);
    let error = pick(&command, &dir.path().join("out"), dir.path()).unwrap_err();
    assert!(
        error
            .to_string()
            .starts_with("could not read the chosen paths: ")
    );
}
