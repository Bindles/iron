//! Running foreign commands with a hard time limit.
//!
//! Three of the four stages shell out to `cargo`. A proof that can hang is not
//! a proof, so every child is bounded by a timeout, its output is drained on two
//! threads — a child that fills a pipe and blocks is a hang as well — and the
//! captured text is capped, because a runaway build can print megabytes and the
//! first and last lines are the ones worth reading.

use std::io::Read;
use std::process::{Command, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How much of a child's output is kept; the rest is drained but discarded.
pub const MAX_CAPTURED_BYTES: usize = 256 * 1024;

/// How often a running child is polled. Small enough that the timeout is
/// respected closely, large enough not to spin a core.
const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// The result of running one command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// False when the program could not be started at all.
    pub started: bool,
    /// The exit code; `None` when the child was killed by a signal or timed out.
    pub code: Option<i32>,
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
}

impl Outcome {
    pub fn success(&self) -> bool {
        self.started && !self.timed_out && self.code == Some(0)
    }

    /// What a human wants to read when something failed: stderr, then stdout,
    /// then the explanation of why nothing ran.
    pub fn output(&self) -> &str {
        if !self.stderr.trim().is_empty() {
            self.stderr.trim()
        } else {
            self.stdout.trim()
        }
    }
}

/// Run `command` with `timeout`, capturing its output.
///
/// This never panics and never blocks past `timeout`: a failure to start, a
/// failed wait, and a timeout are all reported in the returned [`Outcome`].
pub fn run(command: &mut Command, timeout: Duration) -> Outcome {
    command.stdin(Stdio::null());
    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return Outcome {
                started: false,
                code: None,
                timed_out: false,
                stdout: String::new(),
                stderr: format!("could not run `{}`: {error}", describe(command)),
            }
        }
    };

    let stdout = child.stdout.take().map(drain);
    let stderr = child.stderr.take().map(drain);

    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Outcome {
                    started: true,
                    code: None,
                    timed_out: false,
                    stdout: collect(stdout, true),
                    stderr: format!("could not wait for `{}`: {error}", describe(command)),
                };
            }
        }
        if Instant::now() >= deadline {
            timed_out = true;
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(POLL_INTERVAL);
    };

    // A child that spawned its own children can leave the pipes open after it
    // has been killed, and waiting on those readers would make `run` outlive
    // its own timeout. Give them a moment, then detach whatever is left.
    if timed_out {
        let grace = Instant::now() + Duration::from_millis(200);
        while Instant::now() < grace && !(finished(&stdout) && finished(&stderr)) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    let mut stdout = collect(stdout, timed_out);
    let mut stderr = collect(stderr, timed_out);
    if timed_out {
        let note = format!(
            "timed out after {}s; the process was killed",
            timeout.as_secs()
        );
        if stderr.trim().is_empty() {
            stderr = note;
        } else {
            stderr.push('\n');
            stderr.push_str(&note);
        }
    }

    Outcome {
        started: true,
        code: status.and_then(|status| status.code()),
        timed_out,
        stdout: std::mem::take(&mut stdout),
        stderr,
    }
}

/// Read a pipe to the end on its own thread, keeping the first
/// [`MAX_CAPTURED_BYTES`] and then draining without storing.
fn drain<R: Read + Send + 'static>(mut pipe: R) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut kept: Vec<u8> = Vec::new();
        let mut buffer = [0u8; 8192];
        let mut dropped = 0usize;
        loop {
            match pipe.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => {
                    let room = MAX_CAPTURED_BYTES.saturating_sub(kept.len());
                    let take = read.min(room);
                    kept.extend_from_slice(&buffer[..take]);
                    dropped += read - take;
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let mut text = String::from_utf8_lossy(&kept).into_owned();
        if dropped > 0 {
            text.push_str(&format!("\n…{dropped} bytes of output not shown…"));
        }
        text
    })
}

fn finished(handle: &Option<JoinHandle<String>>) -> bool {
    handle
        .as_ref()
        .map(|handle| handle.is_finished())
        .unwrap_or(true)
}

/// Keep what a reader captured. After a timeout a reader may still be blocked
/// on a pipe a grandchild holds, so it is detached rather than joined: the
/// tool must not hang because the program it killed misbehaved.
fn collect(handle: Option<JoinHandle<String>>, detach: bool) -> String {
    match handle {
        Some(handle) if !detach || handle.is_finished() => handle.join().unwrap_or_default(),
        _ => String::new(),
    }
}

/// The command line as a human would type it.
pub fn describe(command: &Command) -> String {
    let mut text = command.get_program().to_string_lossy().into_owned();
    for argument in command.get_args() {
        text.push(' ');
        let argument = argument.to_string_lossy();
        if argument.chars().any(|ch| ch.is_whitespace()) {
            text.push('"');
            text.push_str(&argument);
            text.push('"');
        } else {
            text.push_str(&argument);
        }
    }
    text
}

/// The last `limit` lines of a command's output, for a failure report.
///
/// Build errors put the summary last, so the tail is what a reader needs; the
/// first lines are usually "Compiling ...".
pub fn last_lines(text: &str, limit: usize) -> String {
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let start = lines.len().saturating_sub(limit);
    lines[start..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A command that prints a line and exits zero, on every platform.
    fn echo(message: &str) -> Command {
        let mut command = if cfg!(windows) {
            Command::new("cmd")
        } else {
            Command::new("sh")
        };
        if cfg!(windows) {
            command.args(["/C", "echo", message]);
        } else {
            command.args(["-c", &format!("echo {message}")]);
        }
        command
    }

    /// A command that sleeps longer than any test should wait.
    fn sleep(seconds: u32) -> Command {
        let mut command = if cfg!(windows) {
            Command::new("cmd")
        } else {
            Command::new("sh")
        };
        if cfg!(windows) {
            command.args(["/C", &format!("ping -n {} 127.0.0.1 > nul", seconds + 1)]);
        } else {
            command.args(["-c", &format!("sleep {seconds}")]);
        }
        command
    }

    #[test]
    fn captures_stdout_and_a_zero_exit_code() {
        let outcome = run(&mut echo("proved"), Duration::from_secs(20));
        assert!(outcome.started);
        assert!(outcome.success());
        assert_eq!(outcome.code, Some(0));
        assert!(outcome.stdout.contains("proved"));
        assert!(!outcome.timed_out);
    }

    #[test]
    fn reports_a_missing_program_without_panicking() {
        let mut command = Command::new("rust-anything-no-such-program-anywhere");
        let outcome = run(&mut command, Duration::from_secs(5));
        assert!(!outcome.started);
        assert!(!outcome.success());
        assert!(outcome.stderr.contains("could not run"));
        assert!(outcome.output().contains("could not run"));
    }

    #[test]
    fn kills_a_command_that_outlives_its_timeout() {
        let started = Instant::now();
        let outcome = run(&mut sleep(10), Duration::from_millis(300));
        assert!(outcome.timed_out);
        assert!(!outcome.success());
        assert_eq!(outcome.code, None);
        assert!(outcome.stderr.contains("timed out"));
        assert!(started.elapsed() < Duration::from_secs(9));
    }

    #[test]
    fn failure_exit_codes_are_reported() {
        let mut command = if cfg!(windows) {
            let mut command = Command::new("cmd");
            command.args(["/C", "exit 3"]);
            command
        } else {
            let mut command = Command::new("sh");
            command.args(["-c", "exit 3"]);
            command
        };
        let outcome = run(&mut command, Duration::from_secs(20));
        assert!(outcome.started);
        assert_eq!(outcome.code, Some(3));
        assert!(!outcome.success());
    }

    #[test]
    fn descriptions_quote_arguments_with_spaces() {
        let mut command = Command::new("cargo");
        command.args(["clippy", "--", "-D", "warnings"]);
        assert_eq!(describe(&command), "cargo clippy -- -D warnings");

        let mut command = Command::new("cargo");
        command.arg("a b");
        assert_eq!(describe(&command), "cargo \"a b\"");
    }

    #[test]
    fn last_lines_keeps_the_tail_and_skips_blanks() {
        let text = "one\n\ntwo\nthree\n\n";
        assert_eq!(last_lines(text, 2), "two\nthree");
        assert_eq!(last_lines(text, 10), "one\ntwo\nthree");
        assert_eq!(last_lines("", 4), "");
    }
}
