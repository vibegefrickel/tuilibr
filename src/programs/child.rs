//! The child processes that an app starts and does not wait for: the reap on a thread and the run
//! with a time limit. The module takes each program name from the caller.

use super::wait_on_thread;
use std::io::{self, Read};
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Waits for a killed `child` on a thread called `name`, so the caller does not block.
///
/// The thread leaves no zombie. When the thread does not start, the function kills the child and
/// waits for it here.
pub fn reap_on_thread(child: Child, name: &str) {
    #[expect(
        clippy::let_underscore_must_use,
        reason = "a failed thread start already killed and reaped the child"
    )]
    let _ = wait_on_thread(child, name, drop);
}

/// `Command::output` with a timeout, so a hanging program cannot block an app.
///
/// The function kills a longer run, and the error is `TimedOut` and names the program and the
/// limit. The pipes are read on threads, so a full pipe never blocks the child.
pub fn output_within(mut command: Command, timeout: Duration) -> io::Result<Output> {
    let program = command.get_program().to_string_lossy().into_owned();
    let named = |e: io::Error| io::Error::new(e.kind(), format!("{program}: {e}"));
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(named)?;
    let stdout = read_on_thread(child.stdout.take());
    let stderr = read_on_thread(child.stderr.take());
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(named)? {
            break status;
        }
        if Instant::now() >= deadline {
            #[expect(
                clippy::let_underscore_must_use,
                reason = "a process that ended needs no kill"
            )]
            let _ = child.kill();
            child.wait().map_err(named)?;
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("{program} took more than {timeout:?}"),
            ));
        }
        thread::sleep(OUTPUT_POLL);
    };
    // shortcut: the joins wait with no limit, so a grandchild that keeps a pipe open holds them.
    // Upgrade to a join with the rest of the deadline when a caller runs a program that forks.
    Ok(Output {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

/// A run takes some milliseconds, so the wait polls often.
const OUTPUT_POLL: Duration = Duration::from_millis(1);

/// A full pipe must never block the child.
fn read_on_thread(pipe: Option<impl Read + Send + 'static>) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            #[expect(
                clippy::let_underscore_must_use,
                reason = "a read error keeps the bytes so far, and the exit status tells the rest"
            )]
            let _ = pipe.read_to_end(&mut bytes);
        }
        bytes
    })
}
