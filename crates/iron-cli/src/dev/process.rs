//! Child process staging and readiness probing for `iron dev`.
//!
//! The old child stays alive while the new one builds and starts. On Windows a
//! running executable locks its file, so each child runs from a staged hard
//! link (or copy) of the build output. Readiness is one HTTP response from a
//! fresh loopback port; the refresh proxy switches to that port only after the
//! probe succeeds.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Give the built binary its own directory entry before it runs on Windows.
///
/// A hard link costs no bytes and keeps the build output replaceable, just as
/// `hotreload` stages a worker library. If the filesystem refuses a link, a
/// copy is the fallback. Unix can replace an executable while it runs, so it
/// uses the build output directly.
#[cfg(windows)]
pub(super) fn stage_binary(binary: &Path, package: &str) -> Result<Option<PathBuf>, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = binary
        .parent()
        .ok_or_else(|| format!("{} has no parent directory", binary.display()))?;
    // Remove links left by an earlier dev process that was killed before it
    // could clean up. A link that is still running refuses deletion on
    // Windows, so a live sibling process is not disturbed.
    let prefix = format!(".iron-dev-{package}-");
    if let Ok(entries) = std::fs::read_dir(parent) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.starts_with(&prefix) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    let staged = parent.join(format!(
        "{prefix}{}-{}{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
        std::env::consts::EXE_SUFFIX
    ));
    if std::fs::hard_link(binary, &staged).is_err() {
        std::fs::copy(binary, &staged).map_err(|error| {
            format!("could not stage {} for a reload: {error}", binary.display())
        })?;
    }
    Ok(Some(staged))
}

#[cfg(not(windows))]
pub(super) fn stage_binary(_binary: &Path, _package: &str) -> Result<Option<PathBuf>, String> {
    Ok(None)
}

/// How long one readiness connect attempt may wait.
///
/// A closed loopback port can take the full timeout to refuse on Windows, and
/// the system timer rounds short waits up to about 15 ms. A short timeout
/// keeps that lag small while a bound listener still connects at once.
const PROBE_CONNECT_TIMEOUT: Duration = Duration::from_millis(5);

/// Pause between readiness attempts so a starting child is not spun on.
const PROBE_RETRY: Duration = Duration::from_millis(1);

/// The result of waiting for a freshly spawned child to answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Readiness {
    /// The child answered one HTTP request.
    Ready,
    /// The child exited before it answered.
    Exited,
    /// The timeout passed without an answer.
    TimedOut,
}

/// Wait until a new child answers one HTTP request on loopback, exits, or
/// times out.
///
/// Any valid HTTP response proves the listener is bound and the request path
/// runs; the route does not need to be 200 for an application to be ready.
/// `exited` is polled between probes, so a child that panics at startup fails
/// the swap at once instead of holding the dev loop for the whole timeout.
pub(super) fn wait_until_ready(
    port: u16,
    timeout: Duration,
    mut exited: impl FnMut() -> bool,
) -> Readiness {
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let deadline = Instant::now() + timeout;
    loop {
        if exited() {
            return Readiness::Exited;
        }
        if let Ok(mut stream) = TcpStream::connect_timeout(&address, PROBE_CONNECT_TIMEOUT) {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
            let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
            if stream
                .write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
                .is_ok()
            {
                let mut buffer = [0u8; 64];
                if let Ok(read) = stream.read(&mut buffer) {
                    if read > 0 && buffer[..read].starts_with(b"HTTP/") {
                        return Readiness::Ready;
                    }
                }
            }
        }
        if exited() {
            return Readiness::Exited;
        }
        if Instant::now() >= deadline {
            return Readiness::TimedOut;
        }
        std::thread::sleep(PROBE_RETRY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Temp(PathBuf);

    impl Temp {
        fn new(label: &str) -> Temp {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = std::env::temp_dir().join(format!(
                "iron-cli-process-{}-{label}-{:x}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|duration| duration.as_nanos() as u64)
                    .unwrap_or(0),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&root).unwrap();
            Temp(root)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(windows)]
    #[test]
    fn staging_removes_stale_binaries_before_creating_a_new_link() {
        let temp = Temp::new("stage");
        let binary = temp.0.join("app.exe");
        std::fs::write(&binary, b"fake executable").unwrap();
        let first = stage_binary(&binary, "app").unwrap().unwrap();
        assert!(first.is_file());
        let second = stage_binary(&binary, "app").unwrap().unwrap();
        assert!(
            !first.exists(),
            "a stale link must be removed before the new child"
        );
        assert!(second.is_file());
        let _ = std::fs::remove_file(second);
    }

    #[test]
    fn a_child_answers_its_readiness_probe_and_a_closed_port_times_out() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 512];
            let _ = socket.read(&mut buffer);
            let _ = socket.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
        });
        assert_eq!(
            wait_until_ready(port, Duration::from_secs(2), || false),
            Readiness::Ready
        );
        server.join().unwrap();

        let closed = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let closed_port = closed.local_addr().unwrap().port();
        drop(closed);
        assert_eq!(
            wait_until_ready(closed_port, Duration::from_millis(40), || false),
            Readiness::TimedOut
        );
    }

    #[test]
    fn a_child_that_exits_before_answering_stops_the_wait_at_once() {
        let holder = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = holder.local_addr().unwrap().port();
        drop(holder);
        let started = Instant::now();
        let readiness = wait_until_ready(port, Duration::from_secs(5), || {
            started.elapsed() > Duration::from_millis(20)
        });
        assert_eq!(readiness, Readiness::Exited);
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "an exited child must fail the wait quickly: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_listener_that_starts_after_probing_begins_is_detected_quickly() {
        let holder = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = holder.local_addr().unwrap().port();
        drop(holder);
        let server = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            let listener = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
            let (mut socket, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 512];
            let _ = socket.read(&mut buffer);
            let _ = socket.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
        });
        let started = Instant::now();
        assert_eq!(
            wait_until_ready(port, Duration::from_secs(2), || false),
            Readiness::Ready
        );
        let elapsed = started.elapsed();
        server.join().unwrap();
        assert!(
            elapsed < Duration::from_millis(200),
            "a late listener was detected after {elapsed:?}"
        );
        assert!(
            elapsed >= Duration::from_millis(20),
            "the probe must not report ready before the listener starts: {elapsed:?}"
        );
    }
}
