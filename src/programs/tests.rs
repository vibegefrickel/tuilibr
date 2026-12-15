//! The program runs against small shell scripts in a temp folder: no test opens a browser or
//! writes the clipboard.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

#[cfg(feature = "pictures")]
use super::output_within;
use super::{Reaper, copy, find_on_path, is_openable_link, launch, open};
use std::process::Command;

/// An executable shell script `name` in `dir` with `body`. The tests of `picker` take it too.
pub(crate) fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn the_lookup_finds_the_first_executable_file() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    fs::write(first.path().join("tool"), "not executable").unwrap();
    let found = script(second.path(), "tool", "exit 0");
    let path = std::env::join_paths([
        "",
        first.path().to_str().unwrap(),
        second.path().to_str().unwrap(),
    ])
    .unwrap();
    assert_eq!(find_on_path("tool", Some(&path)), Some(found));
    assert_eq!(find_on_path("none", Some(&path)), None);
    assert_eq!(find_on_path("tool", None), None);
}

#[test]
fn a_folder_with_the_name_of_the_program_is_no_program() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("tool")).unwrap();
    let path = OsString::from(dir.path());
    assert_eq!(find_on_path("tool", Some(&path)), None);
}

#[test]
fn open_passes_the_option_end_and_then_the_target() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("arguments");
    let program = script(
        dir.path(),
        "open",
        &format!(
            "for argument in \"$@\"; do printf '%s\\n' \"$argument\" >> '{}'; done",
            log.display()
        ),
    );
    let target = "https://example.com/?a=1 -a Calculator";
    open(&program, target).unwrap();
    assert_eq!(fs::read_to_string(log).unwrap(), format!("--\n{target}\n"));
}

#[test]
fn a_failing_or_missing_program_is_an_error_with_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let failing = script(dir.path(), "open", "exit 1");
    let error = open(&failing, "https://example.com").unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("{} exited with status 1", failing.display())
    );
    let missing = dir.path().join("none");
    let error = open(&missing, "https://example.com").unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    let text = error.to_string();
    assert!(
        text.starts_with(&format!("start {}: ", missing.display())),
        "{text}"
    );
    let failing_copy = script(dir.path(), "pbcopy", "cat > /dev/null; exit 1");
    let error = copy(&failing_copy, "text").unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("{} exited with status 1", failing_copy.display())
    );
    let error = copy(&missing, "text").unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    assert!(error.to_string().contains("start "), "{error}");
}

#[test]
fn a_program_that_a_signal_stops_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let killed = script(dir.path(), "open", "kill -9 $$");
    let error = open(&killed, "https://example.com").unwrap_err();
    assert!(error.to_string().contains(" stopped: "), "{error}");
}

#[test]
fn copy_writes_the_text_to_the_stdin_of_the_program() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("clipboard");
    let program = script(dir.path(), "pbcopy", &format!("cat > '{}'", log.display()));
    copy(&program, "https://example.org/ä").unwrap();
    assert_eq!(fs::read_to_string(log).unwrap(), "https://example.org/ä");
}

#[test]
fn launch_returns_at_once_and_reports_the_exit_later() {
    let dir = tempfile::tempdir().unwrap();
    let program = script(dir.path(), "player", "exit 3");
    let (sender, exits) = mpsc::channel();
    launch(&program, ["one", "two"], move |exit| {
        sender.send(exit.map(|status| status.code())).unwrap();
    })
    .unwrap();
    let exit = exits.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(exit.unwrap(), Some(3));
    let missing = dir.path().join("none");
    let error = launch(&missing, [""; 0], |_| {}).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    assert!(error.to_string().contains("start "), "{error}");
}

#[test]
fn a_reaper_without_its_thread_kills_and_reaps_the_child() {
    let child = Command::new("sleep").arg("30").spawn().unwrap();
    let pid = child.id().to_string();
    drop(Reaper(Some(child)));
    // `kill -0` fails for a pid that no longer exists: the child is dead and reaped.
    let alive = Command::new("kill")
        .args(["-0", &pid])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(!alive.success(), "the child {pid} still exists");
}

#[test]
fn only_web_and_mail_links_open() {
    for link in [
        "http://a.example",
        "HTTPS://a.example",
        "mailto:me@a.example",
    ] {
        assert!(is_openable_link(link), "{link}");
    }
    for link in [
        "file:///Applications/Calculator.app",
        "-a Calculator",
        "javascript:alert(1)",
        "a.example",
        "",
    ] {
        assert!(!is_openable_link(link), "{link}");
    }
}

#[cfg(feature = "pictures")]
#[test]
fn hanging_program_times_out_and_pipes_are_read() {
    // `sleep` itself, not a shell: the kill reaches the direct child only, and a shell that forks
    // leaves `sleep` alive with the pipes open.
    let mut command = Command::new("sleep");
    command.arg("30");
    let started = std::time::Instant::now();
    let error = output_within(command, Duration::from_millis(50)).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the kill ends the wait"
    );

    let mut command = Command::new("/bin/sh");
    command.args(["-c", "printf out; printf err >&2; exit 3"]);
    let output = output_within(command, Duration::from_secs(10)).unwrap();
    assert_eq!(
        (output.stdout, output.stderr),
        (b"out".to_vec(), b"err".to_vec())
    );
    assert_eq!(output.status.code(), Some(3));
}
