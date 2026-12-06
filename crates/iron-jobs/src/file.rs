//! The file-backed adapter: a queue that survives a restart.
//!
//! One JSON file holds every waiting job. Enqueue and every attempt rewrite
//! it through a temporary file and a rename, so a reader never sees half a
//! record. A worker opens the same path, registers the job kinds it knows,
//! and drains the queue; the file is the queue, so a restart does not lose
//! a waiting job.
//!
//! ## The file format
//!
//! ```json
//! {
//!   "version": 1,
//!   "next_id": 2,
//!   "jobs": [
//!     {
//!       "id": 1,
//!       "queue": "default",
//!       "kind": "welcome",
//!       "payload": { "user_id": 7 },
//!       "attempts": 0
//!     }
//!   ]
//! }
//! ```
//!
//! `version` is checked on open. `kind` is [`JobCodec::kind`]; it is part of
//! the format, so renaming a kind orphans records written under the old one.
//! `attempts` is how many calls to [`Job::perform`](crate::Job::perform)
//! already happened, so a retry that crosses a restart still counts toward
//! [`Job::max_attempts`](crate::Job::max_attempts). The payload is whatever
//! [`JobCodec::encode`] wrote.
//!
//! ## Durability boundary
//!
//! The file is a single host's filesystem, not a shared broker: two
//! processes must not open the same path at once (there is no lock), and a
//! network filesystem's rename semantics are the operator's risk. A job is
//! removed after `perform` returns and the file is rewritten, so a crash in
//! that window runs the job again after a restart: delivery is at least
//! once, the usual guarantee of a durable queue. A crash before the next
//! attempt leaves the stored attempt count in place, so a retry does not
//! start over.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use iron::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::adapter::{Adapter, PerformFuture};
use crate::job::{Job, JobCodec, Outcome};
use crate::run::Runner;

/// The format version written to and required from the file.
const VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredJob {
    id: u64,
    queue: String,
    kind: String,
    payload: Value,
    #[serde(default)]
    attempts: u32,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredFile {
    version: u32,
    next_id: u64,
    jobs: Vec<StoredJob>,
}

type Decoder = Arc<dyn Fn(&Value) -> Result<Box<dyn Job>> + Send + Sync>;

struct State {
    next_id: u64,
    jobs: Vec<StoredJob>,
    /// Records a worker has taken and not finished. In-memory only: a crash
    /// leaves the record in the file, so it is retried after a restart.
    claimed: HashSet<u64>,
    decoders: HashMap<&'static str, Decoder>,
    /// Queue names interned so an outcome can name a queue loaded from the
    /// file as `&'static str`. There are few queue names, so the leak is
    /// bounded by the application's configuration.
    queues: HashMap<String, &'static str>,
}

/// A queue stored in one JSON file, so a restart does not lose waiting jobs.
///
/// ```ignore
/// let adapter = FileAdapter::open("tmp/queue.json")?;
/// adapter.register::<Welcome>();
/// let queue = Queue::new(adapter);
/// queue.enqueue_serialized(Welcome { user_id: 7 })?;
/// ```
///
/// That example is `ignore`d because `Welcome` is the application's job type.
///
/// Only [`JobCodec`] jobs can be enqueued here: a plain [`Job`] is behaviour
/// with no written form. Use [`Queue::enqueue_serialized`](crate::Queue::enqueue_serialized)
/// rather than `enqueue`. A kind with no registered decoder is removed from
/// the queue and reported as a failed outcome, so one unreadable record does
/// not block the worker forever.
pub struct FileAdapter {
    path: PathBuf,
    state: Mutex<State>,
}

impl fmt::Debug for FileAdapter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FileAdapter")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl FileAdapter {
    /// Open `path`, creating its parent directory and an empty queue if the
    /// file does not exist.
    ///
    /// ```no_run
    /// use iron_jobs::FileAdapter;
    ///
    /// # fn main() -> iron::Result<()> {
    /// let adapter = FileAdapter::open("tmp/queue.json")?;
    /// assert_eq!(adapter.path(), std::path::Path::new("tmp/queue.json"));
    /// # Ok(())
    /// # }
    /// ```
    pub fn open(path: impl Into<PathBuf>) -> Result<FileAdapter> {
        let path = path.into();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|error| io_error(&path, error))?;
            }
        }
        let (next_id, jobs) = if path.exists() {
            let text = fs::read_to_string(&path).map_err(|error| io_error(&path, error))?;
            let file: StoredFile = serde_json::from_str(&text).map_err(|error| {
                Error::internal(format!(
                    "the job file {} is not valid JSON: {error}",
                    path.display()
                ))
            })?;
            if file.version != VERSION {
                return Err(Error::internal(format!(
                    "the job file {} has format version {}, but this build reads version {VERSION}",
                    path.display(),
                    file.version
                )));
            }
            let highest = file.jobs.iter().map(|job| job.id + 1).max().unwrap_or(1);
            (file.next_id.max(highest), file.jobs)
        } else {
            (1, Vec::new())
        };

        Ok(FileAdapter {
            path,
            state: Mutex::new(State {
                next_id,
                jobs,
                claimed: HashSet::new(),
                decoders: HashMap::new(),
                queues: HashMap::new(),
            }),
        })
    }

    /// The file this adapter reads and writes.
    ///
    /// ```no_run
    /// use iron_jobs::FileAdapter;
    ///
    /// # fn main() -> iron::Result<()> {
    /// let adapter = FileAdapter::open("tmp/queue.json")?;
    /// assert_eq!(adapter.path(), std::path::Path::new("tmp/queue.json"));
    /// # Ok(())
    /// # }
    /// ```
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Register the decoder for `J`, so a stored record of its kind can run.
    ///
    /// Registration is per adapter instance. A worker registers every job
    /// kind it may meet before it starts, as a Rails worker loads the job
    /// classes; a record with no decoder is reported and removed.
    ///
    /// ```no_run
    /// use iron_jobs::{FileAdapter, Job, JobCodec};
    ///
    /// struct Welcome { user_id: i64 }
    ///
    /// impl Job for Welcome {
    ///     fn perform(&mut self) -> iron::Result<()> { Ok(()) }
    /// }
    ///
    /// impl JobCodec for Welcome {
    ///     fn kind() -> &'static str { "welcome" }
    ///     fn encode(&self) -> serde_json::Value {
    ///         serde_json::json!({ "user_id": self.user_id })
    ///     }
    ///     fn decode(payload: &serde_json::Value) -> iron::Result<Self> {
    ///         Ok(Welcome { user_id: payload["user_id"].as_i64().unwrap_or(0) })
    ///     }
    /// }
    ///
    /// # fn main() -> iron::Result<()> {
    /// let adapter = FileAdapter::open("tmp/queue.json")?;
    /// adapter.register::<Welcome>();
    /// # Ok(())
    /// # }
    /// ```
    pub fn register<J: JobCodec + 'static>(&self) {
        let decoder: Decoder = Arc::new(|payload: &Value| -> Result<Box<dyn Job>> {
            Ok(Box::new(J::decode(payload)?))
        });
        self.lock().decoders.insert(J::kind(), decoder);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().expect("the file queue lock was poisoned")
    }

    fn persist(&self, state: &State) -> Result<()> {
        let file = StoredFile {
            version: VERSION,
            next_id: state.next_id,
            jobs: state.jobs.clone(),
        };
        let text = serde_json::to_string_pretty(&file).map_err(|error| {
            Error::internal(format!(
                "could not serialise the job file {}: {error}",
                self.path.display()
            ))
        })?;
        let mut temporary = self.path.as_os_str().to_owned();
        temporary.push(".tmp");
        let temporary = PathBuf::from(temporary);
        fs::write(&temporary, text).map_err(|error| io_error(&temporary, error))?;
        fs::rename(&temporary, &self.path).map_err(|error| io_error(&self.path, error))
    }

    /// Run one claimed record to an outcome. A permitted retry is written
    /// down before the next attempt, so the attempt count survives a crash.
    fn run(&self, record: StoredJob, job: Box<dyn Job>) -> Outcome {
        let mut runner = Runner::resume(job, record.attempts);
        let queue = runner.queue();
        loop {
            if let Some(outcome) = runner.attempt() {
                let _ = self.remove(record.id);
                return outcome;
            }
            if let Err(error) = self.record_attempt(record.id, runner.attempts()) {
                // The record stays in the file with its previous attempt
                // count, so a later worker can try again.
                let _ = self.unclaim(record.id);
                return Outcome::Failed {
                    queue,
                    attempts: runner.attempts(),
                    error,
                };
            }
        }
    }

    fn record_attempt(&self, id: u64, attempts: u32) -> Result<()> {
        let mut state = self.lock();
        let previous = state
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .map(|record| {
                let previous = record.attempts;
                record.attempts = attempts;
                previous
            });
        if let Err(error) = self.persist(&state) {
            // Keep the in-memory count equal to the bytes on disk; the
            // caller unclaims the record and reports the failure.
            if let (Some(previous), Some(record)) =
                (previous, state.jobs.iter_mut().find(|job| job.id == id))
            {
                record.attempts = previous;
            }
            return Err(error);
        }
        Ok(())
    }

    fn remove(&self, id: u64) -> Result<()> {
        let mut state = self.lock();
        state.jobs.retain(|job| job.id != id);
        state.claimed.remove(&id);
        self.persist(&state)
    }

    fn unclaim(&self, id: u64) -> Result<()> {
        self.lock().claimed.remove(&id);
        Ok(())
    }

    fn intern(&self, queue: &str) -> &'static str {
        let mut state = self.lock();
        if let Some(name) = state.queues.get(queue) {
            return name;
        }
        let name: &'static str = Box::leak(queue.to_string().into_boxed_str());
        state.queues.insert(queue.to_string(), name);
        name
    }
}

impl Adapter for FileAdapter {
    fn enqueue(&self, _job: Box<dyn Job>) -> Result<()> {
        Err(Error::internal(
            "this adapter persists only serialised jobs; use Queue::enqueue_serialized",
        ))
    }

    fn enqueue_serialized(&self, queue: &str, kind: &str, payload: Value) -> Result<()> {
        let mut state = self.lock();
        let id = state.next_id;
        state.next_id += 1;
        state.jobs.push(StoredJob {
            id,
            queue: queue.to_string(),
            kind: kind.to_string(),
            payload,
            attempts: 0,
        });
        if let Err(error) = self.persist(&state) {
            // A job the file did not accept must not stay in the in-memory
            // queue: the caller will retry the enqueue.
            state.jobs.retain(|job| job.id != id);
            state.next_id = id;
            return Err(error);
        }
        Ok(())
    }

    fn perform_one<'a>(&'a self, queue: &'a str) -> PerformFuture<'a> {
        Box::pin(async move {
            let (record, decoder) = {
                let mut state = self.lock();
                let index = state
                    .jobs
                    .iter()
                    .position(|job| job.queue == queue && !state.claimed.contains(&job.id))?;
                let record = state.jobs[index].clone();
                state.claimed.insert(record.id);
                let decoder = state.decoders.get(record.kind.as_str()).cloned();
                (record, decoder)
            };

            let Some(decoder) = decoder else {
                let queue = self.intern(&record.queue);
                let _ = self.remove(record.id);
                return Some(Outcome::Failed {
                    queue,
                    attempts: record.attempts,
                    error: Error::internal(format!(
                        "no decoder is registered for job kind `{}`; register it before the worker starts",
                        record.kind
                    )),
                });
            };

            let job = match decoder(&record.payload) {
                Ok(job) => job,
                Err(error) => {
                    let queue = self.intern(&record.queue);
                    let _ = self.remove(record.id);
                    return Some(Outcome::Failed {
                        queue,
                        attempts: record.attempts,
                        error,
                    });
                }
            };

            Some(self.run(record, job))
        })
    }

    fn len(&self, queue: &str) -> usize {
        self.lock()
            .jobs
            .iter()
            .filter(|job| job.queue == queue)
            .count()
    }
}

fn io_error(path: &Path, error: std::io::Error) -> Error {
    Error::internal(format!("job file {} failed: {error}", path.display()))
}
