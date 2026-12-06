//! Signed URLs and direct uploads: expiry, tampering, method binding, and
//! the same accept path on the disk and memory services.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use iron::Error;
use iron_storage::signed::testing::KeyedFnvSigner;
use iron_storage::{DirectUpload, DiskService, MemoryService, Service, SignedUrl, SignedUrlError};

fn now() -> u64 {
    iron::time::now_unix().max(0) as u64
}

fn signer() -> KeyedFnvSigner {
    KeyedFnvSigner::new("storage signed-url tests")
}

fn temp_root(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the system clock is after the epoch")
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "iron-storage-signed-{name}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).expect("the test can create a temporary directory");
    root
}

fn cleanup(root: &Path) {
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_signed_url_verifies_until_its_expiry() {
    let signer = signer();
    let now = now();
    let expires = now + 300;
    let url = SignedUrl::for_get("uploads/file.txt", expires, &signer).unwrap();

    assert_eq!(url.key(), "uploads/file.txt");
    assert_eq!(url.method(), "GET");
    assert_eq!(url.expires(), expires);
    assert!(url.verify(&signer, now).is_ok());

    // The expiry is inclusive: the last second still works.
    assert!(url.verify(&signer, expires).is_ok());
    assert_eq!(
        url.verify(&signer, expires + 1).unwrap_err(),
        SignedUrlError::Expired {
            expires,
            now: expires + 1
        }
    );

    let parsed = SignedUrl::parse(url.key(), "get", &expires.to_string(), url.signature()).unwrap();
    assert_eq!(parsed.method(), "GET");
    assert!(parsed.verify(&signer, now).is_ok());

    let rendered = url.url("https://example.test/blobs/");
    assert!(
        rendered.starts_with(&format!(
            "https://example.test/blobs/uploads/file.txt?expires={expires}&signature="
        )),
        "{rendered}"
    );
}

#[test]
fn a_signed_url_rejects_a_changed_key_expiry_or_method() {
    let signer = signer();
    let now = now();
    let expires = now + 300;
    let url = SignedUrl::for_get("uploads/file.txt", expires, &signer).unwrap();

    let other_key = SignedUrl::parse(
        "uploads/other.txt",
        "GET",
        &expires.to_string(),
        url.signature(),
    )
    .unwrap();
    assert_eq!(
        other_key.verify(&signer, now).unwrap_err(),
        SignedUrlError::InvalidSignature
    );

    let other_expiry = SignedUrl::parse(
        url.key(),
        "GET",
        &(expires + 1).to_string(),
        url.signature(),
    )
    .unwrap();
    assert_eq!(
        other_expiry.verify(&signer, now).unwrap_err(),
        SignedUrlError::InvalidSignature
    );

    let put = SignedUrl::new(url.key(), "PUT", expires, &signer).unwrap();
    assert!(put.verify(&signer, now).is_ok());
    assert_eq!(
        put.verify_for("GET", &signer, now).unwrap_err(),
        SignedUrlError::WrongMethod {
            expected: "PUT".to_string(),
            actual: "GET".to_string()
        }
    );

    // A signature from another signer is not accepted.
    let elsewhere = KeyedFnvSigner::new("another secret");
    assert_eq!(
        url.verify(&elsewhere, now).unwrap_err(),
        SignedUrlError::InvalidSignature
    );
}

#[test]
fn missing_and_malformed_parts_are_typed() {
    assert_eq!(
        SignedUrl::parse("", "GET", "1", "sig").unwrap_err(),
        SignedUrlError::Missing("key")
    );
    assert_eq!(
        SignedUrl::parse("uploads/file.txt", "GET", "soon", "sig").unwrap_err(),
        SignedUrlError::Malformed("expires")
    );
    assert_eq!(
        SignedUrl::parse("../file.txt", "GET", "1", "sig").unwrap_err(),
        SignedUrlError::Malformed("key")
    );
    assert_eq!(
        DirectUpload::parse("uploads/file.txt", "text/plain", "64", "", "sig").unwrap_err(),
        SignedUrlError::Missing("expires")
    );
}

async fn direct_upload_round_trip(service: &dyn Service) {
    let signer = signer();
    let expires = now() + 300;
    let upload =
        DirectUpload::new("uploads/greeting.txt", "text/plain", 64, expires, &signer).unwrap();

    assert_eq!(upload.key(), "uploads/greeting.txt");
    assert_eq!(upload.content_type(), "text/plain");
    assert_eq!(upload.max_bytes(), 64);
    assert!(upload.url("/direct").contains("content_type=text%2Fplain"));

    let blob = service
        .accept_direct_upload(&upload, "text/plain", b"hello upload", &signer)
        .await
        .unwrap();

    assert_eq!(blob.key, "uploads/greeting.txt");
    assert_eq!(blob.filename, "greeting.txt");
    assert_eq!(blob.content_type, "text/plain");
    assert_eq!(blob.byte_size, b"hello upload".len() as u64);
    assert_eq!(
        service.download(&blob.key).await.unwrap(),
        b"hello upload",
        "the uploaded bytes are the stored bytes"
    );
}

#[tokio::test]
async fn a_direct_upload_round_trips_on_the_memory_service() {
    let service = MemoryService::new();
    direct_upload_round_trip(&service).await;
}

#[tokio::test]
async fn a_direct_upload_round_trips_on_the_disk_service() {
    let root = temp_root("round-trip");
    let service = DiskService::new(&root).unwrap();
    direct_upload_round_trip(&service).await;
    assert!(root.join("uploads/greeting.txt").is_file());
    cleanup(&root);
}

#[tokio::test]
async fn a_direct_upload_rejects_expiry_tampering_and_oversize() {
    let signer = signer();
    let now = now();
    let expires = now + 300;
    let upload = DirectUpload::new("uploads/file.txt", "text/plain", 8, expires, &signer).unwrap();

    let other_key = DirectUpload::parse(
        "uploads/other.txt",
        "text/plain",
        "8",
        &expires.to_string(),
        upload.signature(),
    )
    .unwrap();
    assert_eq!(
        other_key
            .accept("text/plain", b"hello", &signer, now)
            .unwrap_err(),
        SignedUrlError::InvalidSignature
    );

    let other_length = DirectUpload::parse(
        "uploads/file.txt",
        "text/plain",
        "9",
        &expires.to_string(),
        upload.signature(),
    )
    .unwrap();
    assert_eq!(
        other_length
            .accept("text/plain", b"hello", &signer, now)
            .unwrap_err(),
        SignedUrlError::InvalidSignature
    );

    let expired = DirectUpload::new("uploads/file.txt", "text/plain", 8, 0, &signer).unwrap();
    assert_eq!(
        expired
            .accept("text/plain", b"hello", &signer, now)
            .unwrap_err(),
        SignedUrlError::Expired { expires: 0, now }
    );

    assert_eq!(
        upload
            .accept("text/plain", b"123456789", &signer, now)
            .unwrap_err(),
        SignedUrlError::TooLarge {
            declared: 8,
            actual: 9
        }
    );

    assert_eq!(
        upload
            .accept("image/png", b"hello", &signer, now)
            .unwrap_err(),
        SignedUrlError::ContentTypeMismatch {
            declared: "text/plain".to_string(),
            actual: "image/png".to_string()
        }
    );

    // Nothing was stored by any refused upload.
    let service: Arc<dyn Service> = Arc::new(MemoryService::new());
    assert!(matches!(
        service
            .accept_direct_upload(&expired, "text/plain", b"hello", &signer)
            .await
            .unwrap_err(),
        Error::Forbidden(_)
    ));
    assert!(matches!(
        service
            .accept_direct_upload(&upload, "text/plain", b"123456789", &signer)
            .await
            .unwrap_err(),
        Error::PayloadTooLarge(_)
    ));
    assert!(!service.exists("uploads/file.txt").await.unwrap());
}

#[tokio::test]
async fn a_direct_upload_token_is_bound_to_put() {
    let signer = signer();
    let expires = now() + 300;
    let upload = DirectUpload::new("uploads/file.txt", "text/plain", 8, expires, &signer).unwrap();

    // The same signed bytes interpreted as a GET are not a GET signature.
    let as_get = SignedUrl::parse(
        upload.key(),
        "GET",
        &expires.to_string(),
        upload.signature(),
    )
    .unwrap();
    assert_eq!(
        as_get.verify(&signer, now()).unwrap_err(),
        SignedUrlError::InvalidSignature
    );
}
