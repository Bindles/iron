//! The queue's public behaviour: enqueue and perform, FIFO order, queue
//! names, the inline adapter, retries and recorded failures.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iron::Error;
use iron_jobs::{FileAdapter, InlineAdapter, Job, JobCodec, MemoryAdapter, Outcome, Queue};
use serde_json::{json, Value};
use tokio::time::timeout;

/// A job whose only effect is one count.
struct Count(Arc<AtomicUsize>);

impl Job for Count {
    fn perform(&mut self) -> iron::Result<()> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// A job that records its name into a shared list, so a test can read the
/// order the adapter performed them in.
struct Record(&'static str, Arc<Mutex<Vec<&'static str>>>);

impl Job for Record {
    fn perform(&mut self) -> iron::Result<()> {
        self.1.lock().unwrap().push(self.0);
        Ok(())
    }
}

/// A job on a queue other than `default`.
struct Mailer(Arc<AtomicUsize>);

impl Job for Mailer {
    fn queue(&self) -> &'static str {
        "mailers"
    }

    fn perform(&mut self) -> iron::Result<()> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// A job that always fails, to prove the default has no retry.
struct Fails(Arc<AtomicUsize>);

impl Job for Fails {
    fn perform(&mut self) -> iron::Result<()> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(Error::internal("always fails"))
    }
}

/// A job that fails its first `failures` attempts.
struct Flaky {
    attempts: Arc<AtomicUsize>,
    failures: usize,
    max_attempts: u32,
}

impl Job for Flaky {
    fn max_attempts(&self) -> u32 {
        self.max_attempts
    }

    fn perform(&mut self) -> iron::Result<()> {
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        if attempt <= self.failures {
            Err(Error::internal("the job failed"))
        } else {
            Ok(())
        }
    }
}

#[tokio::test]
async fn enqueue_then_perform_one_runs_the_job() {
    let queue = Queue::new(MemoryAdapter::new());
    let runs = Arc::new(AtomicUsize::new(0));

    queue.enqueue(Count(runs.clone())).unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 0);
    assert_eq!(queue.len("default"), 1);
    assert!(!queue.is_empty("default"));

    let outcome = queue.perform_one("default").await.unwrap();
    assert!(outcome.is_success());
    assert_eq!(outcome.attempts(), 1);
    assert_eq!(outcome.queue(), "default");
    assert!(outcome.error().is_none());
    assert_eq!(runs.load(Ordering::SeqCst), 1);

    assert!(queue.is_empty("default"));
    assert!(queue.perform_one("default").await.is_none());
}

#[tokio::test]
async fn jobs_run_in_fifo_order() {
    let queue = Queue::new(MemoryAdapter::new());
    let order = Arc::new(Mutex::new(Vec::new()));

    queue.enqueue(Record("first", order.clone())).unwrap();
    queue.enqueue(Record("second", order.clone())).unwrap();
    queue.enqueue(Record("third", order.clone())).unwrap();
    assert!(order.lock().unwrap().is_empty());

    assert!(queue.perform_one("default").await.unwrap().is_success());
    assert_eq!(*order.lock().unwrap(), vec!["first"]);

    let outcomes = queue.perform_all("default").await;
    assert_eq!(outcomes.len(), 2);
    assert!(outcomes.iter().all(Outcome::is_success));
    assert_eq!(*order.lock().unwrap(), vec!["first", "second", "third"]);
    assert!(queue.is_empty("default"));
}

#[tokio::test]
async fn queue_names_isolate_jobs() {
    let queue = Queue::new(MemoryAdapter::new());
    let runs = Arc::new(AtomicUsize::new(0));

    queue.enqueue(Count(runs.clone())).unwrap();
    queue.enqueue(Mailer(runs.clone())).unwrap();
    assert_eq!(queue.len("default"), 1);
    assert_eq!(queue.len("mailers"), 1);

    // A worker on `mailers` does not see the default job.
    assert!(queue.perform_one("mailers").await.is_some());
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert!(queue.perform_one("mailers").await.is_none());
    assert_eq!(queue.len("default"), 1);

    assert!(queue.perform_one("default").await.is_some());
    assert_eq!(runs.load(Ordering::SeqCst), 2);
    assert!(queue.is_empty("default"));
}

#[tokio::test]
async fn inline_adapter_runs_on_enqueue() {
    let inline = InlineAdapter::new();
    let queue = Queue::new(inline.clone());
    let runs = Arc::new(AtomicUsize::new(0));

    queue.enqueue(Count(runs.clone())).unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1, "ran before returning");
    assert_eq!(inline.outcomes().len(), 1);
    assert!(inline.last().unwrap().is_success());
    assert!(queue.is_empty("default"));
    assert!(queue.perform_one("default").await.is_none());
}

#[tokio::test]
async fn a_retry_runs_the_job_again_until_it_succeeds() {
    let queue = Queue::new(MemoryAdapter::new());
    let attempts = Arc::new(AtomicUsize::new(0));
    queue
        .enqueue(Flaky {
            attempts: attempts.clone(),
            failures: 2,
            max_attempts: 3,
        })
        .unwrap();

    let outcome = queue.perform_one("default").await.unwrap();
    assert!(outcome.is_success());
    assert_eq!(outcome.attempts(), 3);
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
    assert!(queue.is_empty("default"));
}

#[tokio::test]
async fn exhausted_retries_report_the_final_error_and_do_not_loop() {
    let queue = Queue::new(MemoryAdapter::new());
    let attempts = Arc::new(AtomicUsize::new(0));
    queue
        .enqueue(Flaky {
            attempts: attempts.clone(),
            failures: 5,
            max_attempts: 2,
        })
        .unwrap();

    let outcome = queue.perform_one("default").await.unwrap();
    assert!(outcome.is_failure());
    assert_eq!(outcome.attempts(), 2);
    assert_eq!(
        outcome.error().unwrap().message(),
        "the job failed",
        "the job's own error, not a wrapper"
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert!(queue.is_empty("default"));
    assert!(queue.perform_one("default").await.is_none());
}

#[tokio::test]
async fn a_failure_does_not_stop_the_next_job() {
    let queue = Queue::new(MemoryAdapter::new());
    let failed = Arc::new(AtomicUsize::new(0));
    let runs = Arc::new(AtomicUsize::new(0));

    queue
        .enqueue(Flaky {
            attempts: failed.clone(),
            failures: 1,
            max_attempts: 1,
        })
        .unwrap();
    queue.enqueue(Count(runs.clone())).unwrap();

    let first = queue.perform_one("default").await.unwrap();
    assert!(first.is_failure());
    assert_eq!(first.attempts(), 1);

    let second = queue.perform_one("default").await.unwrap();
    assert!(second.is_success());
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert_eq!(failed.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn inline_failure_is_recorded_and_returned_from_enqueue() {
    let inline = InlineAdapter::new();
    let queue = Queue::new(inline.clone());
    let attempts = Arc::new(AtomicUsize::new(0));

    let error = queue
        .enqueue(Flaky {
            attempts: attempts.clone(),
            failures: 5,
            max_attempts: 2,
        })
        .unwrap_err();
    assert_eq!(error.message(), "the job failed");
    assert_eq!(attempts.load(Ordering::SeqCst), 2);

    let outcome = inline.last().unwrap();
    assert!(outcome.is_failure());
    assert_eq!(outcome.attempts(), 2);
    assert_eq!(queue.len("default"), 0);
    assert!(queue.perform_one("default").await.is_none());

    inline.clear();
    assert!(inline.last().is_none());
}

#[tokio::test]
async fn an_empty_queue_has_nothing_to_perform() {
    let queue = Queue::new(MemoryAdapter::new());
    assert!(queue.is_empty("default"));
    assert_eq!(queue.len("default"), 0);
    assert!(queue.perform_one("default").await.is_none());
    assert!(queue.perform_all("default").await.is_empty());
}

#[tokio::test]
async fn the_default_attempt_limit_runs_a_failing_job_once() {
    let queue = Queue::new(MemoryAdapter::new());
    let attempts = Arc::new(AtomicUsize::new(0));
    queue.enqueue(Fails(attempts.clone())).unwrap();

    let outcome = queue.perform_one("default").await.unwrap();
    assert!(outcome.is_failure());
    assert_eq!(outcome.attempts(), 1, "no retry unless the job asks");
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn with_adapter_keeps_the_inline_records_visible() {
    let inline = Arc::new(InlineAdapter::new());
    let queue = Queue::with_adapter(inline.clone());
    let runs = Arc::new(AtomicUsize::new(0));

    queue.enqueue(Count(runs.clone())).unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert!(inline.last().unwrap().is_success());
}

/// A unique path under the system temporary directory, so tests do not
/// share a queue file.
fn temp_path(label: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut path = std::env::temp_dir();
    path.push(format!(
        "iron-jobs-{}-{stamp}-{}-{label}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    path
}

/// A persistent job whose effect is one line in a file, so a test can see
/// that a copy decoded after a reopen really ran.
struct AppendJob {
    path: String,
    line: String,
}

impl Job for AppendJob {
    fn perform(&mut self) -> iron::Result<()> {
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|error| Error::internal(format!("could not append: {error}")))?;
        writeln!(file, "{}", self.line)
            .map_err(|error| Error::internal(format!("could not append: {error}")))
    }
}

impl JobCodec for AppendJob {
    fn kind() -> &'static str {
        "append"
    }

    fn encode(&self) -> Value {
        json!({ "path": self.path, "line": self.line })
    }

    fn decode(payload: &Value) -> iron::Result<Self> {
        let path = payload["path"]
            .as_str()
            .ok_or_else(|| Error::internal("the append payload has no path"))?;
        let line = payload["line"]
            .as_str()
            .ok_or_else(|| Error::internal("the append payload has no line"))?;
        Ok(AppendJob {
            path: path.to_string(),
            line: line.to_string(),
        })
    }
}

/// A persistent job that always fails, for the retry and resume tests.
struct FlakyJob {
    max_attempts: u32,
}

impl Job for FlakyJob {
    fn max_attempts(&self) -> u32 {
        self.max_attempts
    }

    fn perform(&mut self) -> iron::Result<()> {
        Err(Error::internal("still failing"))
    }
}

impl JobCodec for FlakyJob {
    fn kind() -> &'static str {
        "flaky"
    }

    fn encode(&self) -> Value {
        json!({ "max_attempts": self.max_attempts })
    }

    fn decode(payload: &Value) -> iron::Result<Self> {
        Ok(FlakyJob {
            max_attempts: payload["max_attempts"].as_u64().unwrap_or(3) as u32,
        })
    }
}

/// A job whose failure is final, whether it runs from memory or a file.
struct DiscardJob;

impl Job for DiscardJob {
    fn max_attempts(&self) -> u32 {
        5
    }

    fn discard_on(&self, _error: &Error) -> bool {
        true
    }

    fn perform(&mut self) -> iron::Result<()> {
        Err(Error::internal("do not retry"))
    }
}

impl JobCodec for DiscardJob {
    fn kind() -> &'static str {
        "discard"
    }

    fn encode(&self) -> Value {
        json!({})
    }

    fn decode(_payload: &Value) -> iron::Result<Self> {
        Ok(DiscardJob)
    }
}

#[tokio::test]
async fn discard_on_stops_the_retries() {
    let queue = Queue::new(MemoryAdapter::new());
    queue.enqueue(DiscardJob).unwrap();

    let outcome = queue.perform_one("default").await.unwrap();
    assert!(outcome.is_discarded());
    assert!(outcome.is_failure());
    assert_eq!(outcome.attempts(), 1, "the first failure was discarded");
    assert_eq!(outcome.error().unwrap().message(), "do not retry");
    assert!(queue.is_empty("default"));
}

#[tokio::test]
async fn a_file_adapter_runs_a_job_after_a_reopen() {
    let path = temp_path("queue.json");
    let output = temp_path("output.txt");
    {
        let adapter = FileAdapter::open(&path).unwrap();
        adapter.register::<AppendJob>();
        let queue = Queue::new(adapter);
        queue
            .enqueue_serialized(AppendJob {
                path: output.display().to_string(),
                line: "one".to_string(),
            })
            .unwrap();
        assert_eq!(queue.len("default"), 1);
    }

    {
        let adapter = FileAdapter::open(&path).unwrap();
        adapter.register::<AppendJob>();
        let queue = Queue::new(adapter);
        assert_eq!(queue.len("default"), 1, "the queue survived the reopen");

        let outcome = queue.perform_one("default").await.unwrap();
        assert!(outcome.is_success());
        assert_eq!(outcome.attempts(), 1);
        assert!(queue.is_empty("default"));
    }

    assert_eq!(fs::read_to_string(&output).unwrap(), "one\n");
    let stored: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(stored["jobs"].as_array().unwrap().len(), 0);
    let _ = fs::remove_file(&path);
    let _ = fs::remove_file(&output);
}

#[tokio::test]
async fn a_stored_attempt_count_is_resumed() {
    let path = temp_path("resume.json");
    let stored = json!({
        "version": 1,
        "next_id": 2,
        "jobs": [{
            "id": 1,
            "queue": "default",
            "kind": "flaky",
            "payload": { "max_attempts": 3 },
            "attempts": 1
        }]
    });
    fs::write(&path, serde_json::to_string_pretty(&stored).unwrap()).unwrap();

    let adapter = FileAdapter::open(&path).unwrap();
    adapter.register::<FlakyJob>();
    let queue = Queue::new(adapter);
    let outcome = queue.perform_one("default").await.unwrap();

    assert!(outcome.is_failure());
    assert!(!outcome.is_discarded());
    assert_eq!(outcome.attempts(), 3, "the stored attempt is counted");
    assert_eq!(outcome.error().unwrap().message(), "still failing");
    assert!(queue.is_empty("default"));
    let _ = fs::remove_file(&path);
}

#[tokio::test]
async fn a_file_adapter_discards_without_retrying() {
    let path = temp_path("discard.json");
    let adapter = FileAdapter::open(&path).unwrap();
    adapter.register::<DiscardJob>();
    let queue = Queue::new(adapter);
    queue.enqueue_serialized(DiscardJob).unwrap();

    let outcome = queue.perform_one("default").await.unwrap();
    assert!(outcome.is_discarded());
    assert_eq!(outcome.attempts(), 1);
    assert!(queue.is_empty("default"));
    let _ = fs::remove_file(&path);
}

#[tokio::test]
async fn an_unregistered_kind_is_reported_and_removed() {
    let path = temp_path("unknown.json");
    let adapter = FileAdapter::open(&path).unwrap();
    let queue = Queue::new(adapter);
    queue
        .enqueue_serialized(AppendJob {
            path: "unused".to_string(),
            line: "x".to_string(),
        })
        .unwrap();

    let outcome = queue.perform_one("default").await.unwrap();
    assert!(outcome.is_failure());
    assert!(outcome
        .error()
        .unwrap()
        .message()
        .contains("no decoder is registered"));
    assert!(queue.is_empty("default"));
    let _ = fs::remove_file(&path);
}

#[tokio::test]
async fn a_file_adapter_refuses_a_job_it_cannot_write() {
    let path = temp_path("plain.json");
    let queue = Queue::new(FileAdapter::open(&path).unwrap());
    let error = queue
        .enqueue(Count(Arc::new(AtomicUsize::new(0))))
        .unwrap_err();
    assert!(error.message().contains("serialised"));
    let _ = fs::remove_file(&path);
}

#[tokio::test]
async fn a_retry_delay_does_not_change_the_attempts() {
    let adapter = MemoryAdapter::new().with_retry_delay(Duration::from_millis(1));
    assert_eq!(adapter.retry_delay(), Duration::from_millis(1));
    let queue = Queue::new(adapter);
    let attempts = Arc::new(AtomicUsize::new(0));
    queue
        .enqueue(Flaky {
            attempts: attempts.clone(),
            failures: 1,
            max_attempts: 2,
        })
        .unwrap();

    let outcome = queue.perform_one("default").await.unwrap();
    assert!(outcome.is_success());
    assert_eq!(outcome.attempts(), 2);
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
}

/// The queue file itself crosses a process boundary: the parent writes a job
/// through `FileAdapter`, and a *different OS process* opens the same file,
/// decodes the payload and performs it.
///
/// The child is this same test binary, re-run with `--exact` and a guard
/// environment variable; the child branch returns before the spawn, so the
/// test cannot recurse.
#[tokio::test]
async fn a_file_queue_crosses_an_os_process_boundary() {
    const CHILD_GUARD: &str = "IRON_JOBS_CROSS_PROCESS_CHILD";
    const QUEUE_PATH: &str = "IRON_JOBS_CROSS_PROCESS_QUEUE";
    const TEST_NAME: &str = "a_file_queue_crosses_an_os_process_boundary";

    let queue_path = temp_path("cross-process.json");
    let output = temp_path("cross-process.txt");

    if std::env::var_os(CHILD_GUARD).is_some() {
        let path = std::env::var_os(QUEUE_PATH).expect("the parent passes the queue path");
        let adapter = FileAdapter::open(path).expect("the child opens the shared queue");
        adapter.register::<AppendJob>();
        let queue = Queue::new(adapter);
        assert_eq!(queue.len("default"), 1, "the child sees the parent's job");
        let outcome = queue
            .perform_one("default")
            .await
            .expect("the child can perform");
        assert!(
            outcome.is_success(),
            "the child's job did not succeed: {:?}",
            outcome.error().map(|error| error.message().to_string())
        );
        assert!(queue.is_empty("default"), "the child removed its job");
        return;
    }

    {
        let adapter = FileAdapter::open(&queue_path).unwrap();
        adapter.register::<AppendJob>();
        let queue = Queue::new(adapter);
        queue
            .enqueue_serialized(AppendJob {
                path: output.display().to_string(),
                line: "from another process".to_string(),
            })
            .unwrap();
        assert_eq!(queue.len("default"), 1);
    }

    let executable = std::env::current_exe().expect("the test binary has a path");
    let child = timeout(
        Duration::from_secs(20),
        tokio::process::Command::new(executable)
            .arg("--exact")
            .arg(TEST_NAME)
            .arg("--nocapture")
            .env(CHILD_GUARD, "1")
            .env(QUEUE_PATH, &queue_path)
            .output(),
    )
    .await
    .expect("the child process finishes within the timeout")
    .expect("the child process starts");

    assert!(
        child.status.success(),
        "the child process failed: status={:?}\nstdout={}\nstderr={}",
        child.status,
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr)
    );

    assert_eq!(
        fs::read_to_string(&output).unwrap(),
        "from another process\n",
        "the child ran the parent's job"
    );
    let stored: Value = serde_json::from_str(&fs::read_to_string(&queue_path).unwrap()).unwrap();
    assert_eq!(
        stored["jobs"].as_array().unwrap().len(),
        0,
        "the child removed the job it performed"
    );
    let _ = fs::remove_file(&queue_path);
    let _ = fs::remove_file(&output);
}
