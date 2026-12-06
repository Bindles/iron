//! The storage contract, exercised on both services: a round trip, a
//! missing key, a refused key, and a variant that is stored once.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use iron::Error;
use iron_storage::{checksum, Blob, DiskService, MemoryService, Service, Transformer, Variant};
use tokio::time::timeout;

struct Uppercase;

impl Transformer for Uppercase {
    fn transform(&self, bytes: &[u8]) -> iron::Result<Vec<u8>> {
        Ok(bytes.to_ascii_uppercase())
    }
}

#[derive(Debug, Default)]
struct Counting {
    calls: AtomicUsize,
}

struct Failing;

impl Transformer for Failing {
    fn transform(&self, _bytes: &[u8]) -> iron::Result<Vec<u8>> {
        Err(Error::internal(
            "the image library refused the transformation",
        ))
    }
}

impl Transformer for Counting {
    fn transform(&self, bytes: &[u8]) -> iron::Result<Vec<u8>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(bytes.to_ascii_uppercase())
    }
}

fn temp_root(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the system clock is after the epoch")
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "iron-storage-{name}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).expect("the test can create a temporary directory");
    root
}

fn cleanup(root: &Path) {
    let _ = std::fs::remove_dir_all(root);
}

/// Create a directory link, or report that this machine will not let the
/// test do so. Windows needs Developer Mode or elevation for a symlink.
fn make_dir_link(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_dir(target, link).is_ok()
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, link);
        false
    }
}

#[tokio::test]
async fn disk_round_trip_stores_downloads_and_deletes_a_blob() {
    let root = temp_root("round-trip");
    let service = DiskService::new(&root).unwrap();
    let bytes = b"hello storage";
    let blob = Blob::new("greeting.txt", "text/plain", bytes);

    assert_eq!(blob.byte_size, bytes.len() as u64);
    assert_eq!(blob.checksum, checksum(bytes));
    assert!(blob.key.ends_with("/greeting.txt"));
    assert!(!service.exists(&blob.key).await.unwrap());

    service.upload(&blob, bytes).await.unwrap();
    assert!(service.exists(&blob.key).await.unwrap());
    assert!(root.join(&blob.key).is_file());
    assert_eq!(service.download(&blob.key).await.unwrap(), bytes);

    service.delete(&blob.key).await.unwrap();
    assert!(!service.exists(&blob.key).await.unwrap());
    assert!(matches!(
        service.download(&blob.key).await.unwrap_err(),
        Error::NotFound(_)
    ));
    assert!(matches!(
        service.delete(&blob.key).await.unwrap_err(),
        Error::NotFound(_)
    ));

    cleanup(&root);
}

#[tokio::test]
async fn disk_refuses_keys_that_leave_the_root() {
    let root = temp_root("escape");
    let service = DiskService::new(&root).unwrap();

    for key in [
        "",
        ".",
        "..",
        "../escape.txt",
        "a/../../escape.txt",
        "/escape.txt",
        "C:/escape.txt",
        "a//escape.txt",
        "a\\escape.txt",
    ] {
        let blob = Blob::with_key(key, "escape.txt", "text/plain", b"x");
        for error in [
            service.upload(&blob, b"x").await.unwrap_err(),
            service.download(key).await.unwrap_err(),
            service.delete(key).await.unwrap_err(),
            service.exists(key).await.unwrap_err(),
        ] {
            assert!(
                matches!(error, Error::BadRequest(_)),
                "{key:?} should be a bad request, got {error:?}"
            );
        }
    }

    // Nothing was written next to the root by any of those keys.
    assert!(!root.parent().unwrap().join("escape.txt").exists());
    assert!(!root.join("escape.txt").exists());
    cleanup(&root);
}

#[tokio::test]
async fn a_linked_directory_cannot_create_files_outside_the_root() {
    let root = temp_root("link-root");
    let outside = temp_root("link-outside");
    let link = root.join("link");
    if !make_dir_link(&outside, &link) {
        // A machine that refuses to create a directory link cannot exercise
        // the escape; the service still refuses the key itself below.
        cleanup(&root);
        cleanup(&outside);
        return;
    }

    let service = DiskService::new(&root).unwrap();
    let blob = Blob::with_key(
        "link/created/file.txt",
        "file.txt",
        "text/plain",
        b"outside",
    );
    let error = service.upload(&blob, b"outside").await.unwrap_err();
    assert!(matches!(error, Error::Forbidden(_)), "{error:?}");

    // The write was refused before any directory was created on the other
    // side of the link, not after.
    assert!(
        !outside.join("created").exists(),
        "upload created a directory outside the root"
    );

    cleanup(&root);
    cleanup(&outside);
}

#[tokio::test]
async fn disk_variants_are_stored_once_under_the_blob_key() {
    let root = temp_root("variants");
    let service = DiskService::new(&root).unwrap();
    let original = b"hello storage";
    let blob = Blob::new("greeting.txt", "text/plain", original);
    service.upload(&blob, original).await.unwrap();

    let variant = Variant::new("shout");
    let measured = Counting::default();
    let shout = service.variant(&blob, &variant, &measured).await.unwrap();

    assert_eq!(
        shout.key,
        format!("variants/{}/shout/shout_greeting.txt", blob.key)
    );
    assert_eq!(shout.filename, "shout_greeting.txt");
    assert_eq!(shout.byte_size, original.len() as u64);
    assert_eq!(shout.checksum, checksum(b"HELLO STORAGE"));
    assert_eq!(measured.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        service.download(&shout.key).await.unwrap(),
        b"HELLO STORAGE"
    );
    assert!(root.join(&shout.key).is_file());

    // The original is untouched, and the variant is not transformed twice.
    assert_eq!(service.download(&blob.key).await.unwrap(), original);
    let again = service.variant(&blob, &variant, &measured).await.unwrap();
    assert_eq!(again, shout);
    assert_eq!(measured.calls.load(Ordering::SeqCst), 1);

    cleanup(&root);
}

#[tokio::test]
async fn memory_round_trip_shares_the_map_and_reports_missing_keys() {
    let service = MemoryService::new();
    let bytes = b"in memory";
    let blob = Blob::new("note.txt", "text/plain", bytes);

    service.upload(&blob, bytes).await.unwrap();
    // A clone is a handle to the same store, as a request and a job are.
    assert!(service.clone().exists(&blob.key).await.unwrap());
    assert_eq!(service.download(&blob.key).await.unwrap(), bytes);

    service.delete(&blob.key).await.unwrap();
    assert!(!service.exists(&blob.key).await.unwrap());
    assert!(matches!(
        service.download(&blob.key).await.unwrap_err(),
        Error::NotFound(_)
    ));
    assert!(matches!(
        service.delete(&blob.key).await.unwrap_err(),
        Error::NotFound(_)
    ));
}

#[tokio::test]
async fn memory_variants_use_the_same_derived_key() {
    let service = MemoryService::new();
    let original = b"hello";
    let blob = Blob::new("greeting.txt", "text/plain", original);
    service.upload(&blob, original).await.unwrap();

    let shout = service
        .variant(&blob, &Variant::new("shout"), &Uppercase)
        .await
        .unwrap();
    assert_eq!(
        shout.key,
        format!("variants/{}/shout/shout_greeting.txt", blob.key)
    );
    assert_eq!(service.download(&shout.key).await.unwrap(), b"HELLO");
    assert_eq!(service.download(&blob.key).await.unwrap(), original);
}

#[tokio::test]
async fn a_failed_transformation_stores_no_variant() {
    let service = MemoryService::new();
    let original = b"hello";
    let blob = Blob::new("greeting.txt", "text/plain", original);
    service.upload(&blob, original).await.unwrap();

    let error = service
        .variant(&blob, &Variant::new("thumb"), &Failing)
        .await
        .unwrap_err();
    assert!(matches!(error, Error::Internal(_)));
    let key = Variant::new("thumb").key_for(&blob);
    assert!(!service.exists(&key).await.unwrap());
    assert_eq!(service.download(&blob.key).await.unwrap(), original);
}

#[tokio::test]
async fn a_variant_of_a_missing_blob_is_not_found() {
    let service = MemoryService::new();
    let blob = Blob::with_key("missing/blob.txt", "blob.txt", "text/plain", b"x");

    let error = service
        .variant(&blob, &Variant::new("shout"), &Uppercase)
        .await
        .unwrap_err();
    assert!(matches!(error, Error::NotFound(_)));
    assert!(!service.exists(&blob.key).await.unwrap());
}

#[tokio::test]
async fn the_service_trait_is_object_safe() {
    // A web app holds one backend behind `Arc<dyn Service>`; the default
    // variant method has to be callable through the trait object too.
    let service: std::sync::Arc<dyn Service> = std::sync::Arc::new(MemoryService::new());
    let original = b"hello";
    let blob = Blob::new("greeting.txt", "text/plain", original);
    service.upload(&blob, original).await.unwrap();
    assert_eq!(service.download(&blob.key).await.unwrap(), original);
    let derived = service
        .variant(&blob, &Variant::new("shout"), &Uppercase)
        .await
        .unwrap();
    assert_eq!(service.download(&derived.key).await.unwrap(), b"HELLO");
}

#[tokio::test]
async fn variant_names_are_sanitised_and_keys_are_random() {
    let variant = Variant::new("../shout");
    assert!(!variant.name().contains(".."));
    assert!(!variant.name().is_empty());

    let first = Blob::new("../etc/passwd", "text/plain", b"x");
    let second = Blob::new("passwd", "text/plain", b"x");
    assert!(first.key.ends_with("/passwd"));
    assert!(!first.key.contains(".."));
    assert_ne!(first.key, second.key);

    let service = MemoryService::new();
    service.upload(&first, b"x").await.unwrap();
    let derived = service.variant(&first, &variant, &Uppercase).await.unwrap();
    assert!(derived.key.starts_with(&format!("variants/{}/", first.key)));
    assert!(!derived.key.contains(".."));
}

/// A blob stored by one OS process is readable by another, and the reverse.
///
/// The child is this same test binary, re-run with `--exact` and a guard
/// environment variable. The parent stores a blob first, then the child
/// proves both directions in one spawn: it downloads the parent's bytes and
/// stores a blob the parent then downloads.
#[tokio::test]
async fn a_disk_blob_crosses_an_os_process_boundary() {
    const CHILD_GUARD: &str = "IRON_STORAGE_CROSS_PROCESS_CHILD";
    const ROOT: &str = "IRON_STORAGE_CROSS_PROCESS_ROOT";
    const PARENT_KEY: &str = "IRON_STORAGE_CROSS_PROCESS_PARENT_KEY";
    const CHILD_READ: &str = "IRON_STORAGE_CROSS_PROCESS_CHILD_READ";
    const CHILD_KEY: &str = "IRON_STORAGE_CROSS_PROCESS_CHILD_KEY";
    const TEST_NAME: &str = "a_disk_blob_crosses_an_os_process_boundary";

    let root = temp_root("cross-process");
    let child_read = root.join("the-child-read-the-parent.bin");
    let child_key_file = root.join("the-child-key.txt");

    if std::env::var_os(CHILD_GUARD).is_some() {
        let root = std::env::var_os(ROOT).expect("the parent passes the root");
        let parent_key = std::env::var_os(PARENT_KEY).expect("the parent passes its key");
        let child_read = std::env::var_os(CHILD_READ).expect("the parent passes the capture path");
        let child_key_file = std::env::var_os(CHILD_KEY).expect("the parent passes the key path");

        let service = DiskService::new(root).expect("the child opens the shared root");
        let bytes = service
            .download(&parent_key.to_string_lossy())
            .await
            .expect("the child reads the parent's blob");
        std::fs::write(child_read, &bytes).expect("the child records what it read");

        let own = b"written by the child process";
        let blob = Blob::new("child.txt", "text/plain", own);
        service
            .upload(&blob, own)
            .await
            .expect("the child stores a blob");
        std::fs::write(child_key_file, &blob.key).expect("the child records its key");
        return;
    }

    let service = DiskService::new(&root).unwrap();
    let parent_bytes = b"written by the parent process";
    let parent = Blob::new("parent.txt", "text/plain", parent_bytes);
    service.upload(&parent, parent_bytes).await.unwrap();

    let executable = std::env::current_exe().expect("the test binary has a path");
    let child = timeout(
        Duration::from_secs(20),
        tokio::process::Command::new(executable)
            .arg("--exact")
            .arg(TEST_NAME)
            .arg("--nocapture")
            .env(CHILD_GUARD, "1")
            .env(ROOT, root.as_os_str())
            .env(PARENT_KEY, &parent.key)
            .env(CHILD_READ, &child_read)
            .env(CHILD_KEY, &child_key_file)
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
        std::fs::read(&child_read).unwrap(),
        parent_bytes,
        "the child read the parent's bytes exactly"
    );

    let child_key = std::fs::read_to_string(&child_key_file).unwrap();
    assert_eq!(
        service.download(&child_key).await.unwrap(),
        b"written by the child process",
        "the parent reads the blob the child stored"
    );
    cleanup(&root);
}
