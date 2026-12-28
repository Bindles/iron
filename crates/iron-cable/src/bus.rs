//! A broadcast bus: the seam that carries a broadcast to another server.
//!
//! A [`Server`](crate::Server) with a bus delivers a broadcast to its own
//! subscribers and publishes it. Every server polls the bus and delivers
//! what another server published to its own subscribers, which is the job
//! Rails gives its Redis adapter.
//!
//! [`FileBus`] is the adapter that ships here: an append-only file of JSON
//! lines, shared by the server processes on one host. It is intentionally
//! smaller than Redis. It carries no broker, no subscriptions of its own and
//! no compaction; a deployment with several hosts or a large broadcast
//! volume supplies its own [`Bus`] (a Redis client, a message queue) with
//! the same two operations.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::{Error, Result};

/// One broadcast record: the stream and the message a serialiser produced.
///
/// # Examples
///
/// ```
/// use iron_cable::BusMessage;
/// use serde_json::json;
///
/// let record = BusMessage {
///     stream: "chat:42".to_string(),
///     message: json!({ "body": "hello" }),
/// };
/// assert_eq!(record.stream, "chat:42");
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct BusMessage {
    /// The stream a subscription listens on, such as `chat:42`.
    pub stream: String,
    /// The message, exactly as [`Server::broadcast`](crate::Server::broadcast)
    /// received it.
    pub message: Json,
}

/// A channel between server processes.
///
/// `publish` is synchronous and fire-and-forget, like a broadcast: an
/// adapter that blocks would make a controller wait for the network.
/// `poll` returns every complete record after `cursor` and the cursor for
/// the next call. A record delivered twice is acceptable (the contract is
/// at-least-once); a record lost is not.
///
/// # Examples
///
/// An application takes the trait object, so a file bus and a broker are
/// interchangeable:
///
/// ```
/// use iron_cable::Bus;
/// use serde_json::json;
///
/// fn announce(bus: &dyn Bus) -> iron_cable::Result<()> {
///     bus.publish("chat:42", &json!({ "body": "hello" }))
/// }
/// ```
pub trait Bus: Send + Sync {
    /// Publish one message on `stream`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::Bus;
    /// use serde_json::json;
    ///
    /// fn announce(bus: &dyn Bus) -> iron_cable::Result<()> {
    ///     bus.publish("chat:42", &json!({ "body": "hello" }))
    /// }
    /// ```
    fn publish(&self, stream: &str, message: &Json) -> Result<()>;

    /// Every complete record after `cursor`, oldest first, and the cursor
    /// to pass next. A cursor past the end of the bus is treated as the
    /// start, so a truncated or rotated bus does not stall a poller.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::Bus;
    ///
    /// fn streams(bus: &dyn Bus) -> iron_cable::Result<Vec<String>> {
    ///     let (next, records) = bus.poll(0)?;
    ///     let _ = next;
    ///     Ok(records.into_iter().map(|record| record.stream).collect())
    /// }
    /// ```
    fn poll(&self, cursor: u64) -> Result<(u64, Vec<BusMessage>)>;

    /// The cursor at the current end of the bus.
    ///
    /// A server starts here, so a process that starts after a broadcast did
    /// not replay the history; that is what a pub/sub adapter does. The
    /// default is the start, for a bus that has no meaningful end.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::Bus;
    ///
    /// fn resume_at(bus: &dyn Bus) -> iron_cable::Result<u64> {
    ///     bus.end()
    /// }
    /// ```
    fn end(&self) -> Result<u64> {
        Ok(0)
    }
}

/// The record as the file stores it. Keeping the stream beside the message
/// avoids a delimiter inside either.
#[derive(Serialize, Deserialize)]
struct Wire {
    stream: String,
    message: Json,
}

/// A [`Bus`] over a shared append-only file of JSON lines.
///
/// Every server process on the host opens the same path. A publish appends
/// one line with `O_APPEND`; a poll reads from its cursor to the last
/// newline. A line that is still being written (no trailing newline yet) is
/// left for the next poll, and a malformed line is skipped: a publishing
/// process that died mid-write cannot poison the readers.
///
/// This is a single-host adapter. It is at-least-once: a poll that reads a
/// record and then crashes before advancing its in-memory cursor reads it
/// again, and a message is delivered once per process poll, not deduplicated
/// across processes. The file grows with every broadcast and is never
/// compacted; a long-running deployment rotates it outside this crate (a
/// rotation is safe: a cursor past the new end restarts from zero).
///
/// # Examples
///
/// ```
/// use iron_cable::FileBus;
///
/// let bus = FileBus::new("tmp/cable.jsonl");
/// assert_eq!(bus.path().to_string_lossy(), "tmp/cable.jsonl");
/// ```
#[derive(Debug)]
pub struct FileBus {
    path: PathBuf,
    /// Serialise appends made by this process, so two tasks' lines do not
    /// interleave. Across processes `O_APPEND` keeps each `write_all` at the
    /// end of the file; the lines are small enough for that to be one write
    /// on the platforms this crate supports.
    appends: Mutex<()>,
    /// The file identity seen on the last poll, so a file that is replaced
    /// with one of the same length (a rotation) is detected instead of
    /// silently reading nothing. `None` until the first poll.
    last_seen: Mutex<Option<(u64, SystemTime, Option<SystemTime>)>>,
}

impl FileBus {
    /// A bus at `path`; the file and its directory are created on the first
    /// publish, so constructing the bus does not touch the filesystem.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::FileBus;
    ///
    /// let bus = FileBus::new("tmp/cable.jsonl");
    /// assert!(!bus.path().exists(), "construction creates nothing");
    /// ```
    pub fn new(path: impl Into<PathBuf>) -> FileBus {
        FileBus {
            path: path.into(),
            appends: Mutex::new(()),
            last_seen: Mutex::new(None),
        }
    }

    /// The shared file's path.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::FileBus;
    /// use std::path::Path;
    ///
    /// let bus = FileBus::new("tmp/cable.jsonl");
    /// assert_eq!(bus.path(), Path::new("tmp/cable.jsonl"));
    /// ```
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Bus for FileBus {
    fn publish(&self, stream: &str, message: &Json) -> Result<()> {
        let wire = Wire {
            stream: stream.to_string(),
            message: message.clone(),
        };
        let mut line = serde_json::to_string(&wire)
            .map_err(|error| Error::internal(format!("could not encode a bus record: {error}")))?;
        line.push('\n');

        let _appending = self
            .appends
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|error| {
                    Error::internal(format!(
                        "could not create the bus directory {}: {error}",
                        parent.display()
                    ))
                })?;
            }
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|error| {
                Error::internal(format!(
                    "could not open the bus file {}: {error}",
                    self.path.display()
                ))
            })?;
        file.write_all(line.as_bytes()).map_err(|error| {
            Error::internal(format!(
                "could not append to the bus file {}: {error}",
                self.path.display()
            ))
        })?;
        file.flush().map_err(|error| {
            Error::internal(format!(
                "could not flush the bus file {}: {error}",
                self.path.display()
            ))
        })
    }

    fn poll(&self, cursor: u64) -> Result<(u64, Vec<BusMessage>)> {
        let mut file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok((0, Vec::new()))
            }
            Err(error) => {
                return Err(Error::internal(format!(
                    "could not open the bus file {}: {error}",
                    self.path.display()
                )))
            }
        };
        let metadata = file
            .metadata()
            .map_err(|error| Error::internal(format!("could not stat the bus file: {error}")))?;
        let length = metadata.len();
        let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let created = metadata.created().ok();
        let identity = (length, modified, created);

        // A cursor past the end means the file was truncated or replaced;
        // start over rather than waiting for a position that will never
        // exist again. A cursor that lands exactly at the end of a file
        // whose identity changed since the last poll means a same-length
        // rotation: start over instead of reading nothing.
        let mut last_seen = self
            .last_seen
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let rotated_same_length = last_seen
            .map(|previous| previous != identity && cursor >= length)
            .unwrap_or(false);
        *last_seen = Some(identity);
        drop(last_seen);

        let start = if cursor > length || rotated_same_length {
            0
        } else {
            cursor
        };
        file.seek(SeekFrom::Start(start))
            .map_err(|error| Error::internal(format!("could not seek the bus file: {error}")))?;
        let mut data = Vec::new();
        file.read_to_end(&mut data)
            .map_err(|error| Error::internal(format!("could not read the bus file: {error}")))?;

        // Only newline-terminated records are complete. A writer's partial
        // last line stays unread; the next poll starts at the same cursor.
        let Some(last_newline) = data.iter().rposition(|byte| *byte == b'\n') else {
            return Ok((start, Vec::new()));
        };
        let mut records = Vec::new();
        for line in data[..=last_newline].split(|byte| *byte == b'\n') {
            if line.is_empty() {
                continue;
            }
            match serde_json::from_slice::<Wire>(line) {
                Ok(wire) => records.push(BusMessage {
                    stream: wire.stream,
                    message: wire.message,
                }),
                // A torn or hand-edited line is one record's problem, not
                // the poller's: skip it and keep the bus alive.
                Err(_) => continue,
            }
        }
        Ok((start + last_newline as u64 + 1, records))
    }

    fn end(&self) -> Result<u64> {
        match std::fs::read(&self.path) {
            // Start after the last complete record. Starting at the file's
            // length would put a new server inside a record another process
            // is still appending, and the poll would skip that torn line and
            // lose the record once it completed.
            Ok(contents) => Ok(contents
                .iter()
                .rposition(|byte| *byte == b'\n')
                .map(|index| index as u64 + 1)
                .unwrap_or(0)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(0),
            Err(error) => Err(Error::internal(format!(
                "could not read the bus file {}: {error}",
                self.path.display()
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_path(label: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        std::env::temp_dir().join(format!(
            "iron-cable-bus-{}-{}-{label}.jsonl",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[test]
    fn records_are_read_once_from_the_cursor() {
        let path = temp_path("once");
        let bus = FileBus::new(&path);
        bus.publish("chat:1", &json!({ "body": "one" })).unwrap();
        bus.publish("chat:2", &json!({ "body": "two" })).unwrap();

        assert_eq!(bus.end().unwrap(), std::fs::metadata(&path).unwrap().len());
        let (cursor, records) = bus.poll(0).unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].stream, "chat:1");
        assert_eq!(records[1].message["body"], "two");

        let (next, none) = bus.poll(cursor).unwrap();
        assert_eq!(next, cursor);
        assert!(none.is_empty(), "a poll from the end replays nothing");

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_torn_last_line_waits_for_its_newline() {
        let path = temp_path("torn");
        let bus = FileBus::new(&path);
        bus.publish("chat:1", &json!({ "body": "complete" }))
            .unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(br#"{"stream":"chat:1","message":{"body":"tor"#)
            .unwrap();

        let (cursor, records) = bus.poll(0).unwrap();
        assert_eq!(records.len(), 1, "the torn line is not a record");
        assert_eq!(records[0].message["body"], "complete");

        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"n\"}}\n")
            .unwrap();
        let (_, records) = bus.poll(cursor).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].message["body"], "torn");

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_truncated_file_resets_the_cursor() {
        let path = temp_path("truncated");
        let bus = FileBus::new(&path);
        bus.publish("chat:1", &json!({ "body": "the old message is longer" }))
            .unwrap();
        let (end, _) = bus.poll(0).unwrap();

        std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&path)
            .unwrap();
        bus.publish("chat:1", &json!({ "body": "new" })).unwrap();

        let (_, records) = bus.poll(end).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].message["body"], "new");

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn the_end_cursor_is_the_last_complete_record() {
        let path = temp_path("end-cursor");
        let bus = FileBus::new(&path);
        assert_eq!(bus.end().unwrap(), 0, "a missing bus is empty");

        std::fs::write(&path, br#"{"stream":"chat:1","message":{"body":"tor"#).unwrap();
        assert_eq!(bus.end().unwrap(), 0, "a torn line has no end cursor");

        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"n\"}}\n")
            .unwrap();
        assert_eq!(
            bus.end().unwrap(),
            std::fs::metadata(&path).unwrap().len(),
            "the end is after the newline"
        );

        let _ = std::fs::remove_file(path);
    }
}
