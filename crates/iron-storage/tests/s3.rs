//! S3 service tests.
//!
//! The offline test uses a tiny in-process HTTP server that checks the
//! SigV4 authorization header and stores objects in memory. The ignored
//! live test runs the same round trip against a real bucket when the
//! `IRON_S3_*` variables are set:
//!
//! ```text
//! IRON_S3_ENDPOINT=https://s3.us-east-1.amazonaws.com \
//! IRON_S3_REGION=us-east-1 IRON_S3_BUCKET=my-bucket \
//! IRON_S3_ACCESS_KEY_ID=... IRON_S3_SECRET_ACCESS_KEY=... \
//!     cargo test -p iron-storage --test s3 -- --ignored --nocapture
//! ```
//!
//! Optional variables: `IRON_S3_SESSION_TOKEN`, and `IRON_S3_PATH_STYLE=0`
//! for virtual-hosted endpoints.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use iron::Error;
use iron_storage::{Blob, S3Config, S3Service, Service};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

type Objects = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

struct Stub {
    endpoint: String,
    objects: Objects,
    requests: Arc<Mutex<Vec<String>>>,
    task: JoinHandle<()>,
}

impl Stub {
    fn stop(self) {
        self.task.abort();
    }
}

async fn start_stub() -> Stub {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let objects: Objects = Arc::new(Mutex::new(BTreeMap::new()));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let store = objects.clone();
    let seen = requests.clone();
    let task = tokio::spawn(async move {
        loop {
            let Ok((socket, _)) = listener.accept().await else {
                break;
            };
            let store = store.clone();
            let seen = seen.clone();
            tokio::spawn(async move {
                serve(socket, store, seen).await;
            });
        }
    });
    Stub {
        endpoint: format!("http://{address}"),
        objects,
        requests,
        task,
    }
}

async fn serve(mut socket: TcpStream, objects: Objects, requests: Arc<Mutex<Vec<String>>>) {
    let Some(request) = read_request(&mut socket).await else {
        return;
    };
    let (method, path, headers, body) = request;
    let authorized = headers
        .get("authorization")
        .map(|value| {
            value.starts_with("AWS4-HMAC-SHA256 Credential=test-access/")
                && value.contains("SignedHeaders=host;x-amz-content-sha256;x-amz-date")
                && value.contains(", Signature=")
        })
        .unwrap_or(false);
    let token_is_signed = headers
        .get("x-amz-security-token")
        .map(|token| {
            token == "session-token"
                && headers
                    .get("authorization")
                    .map(|value| value.contains(";x-amz-security-token"))
                    .unwrap_or(false)
        })
        .unwrap_or(true);
    if !authorized || !token_is_signed {
        respond(&mut socket, "403 Forbidden", b"", false).await;
        return;
    }
    requests.lock().unwrap().push(format!("{method} {path}"));

    match method.as_str() {
        "PUT" => {
            objects.lock().unwrap().insert(path, body);
            respond(&mut socket, "200 OK", b"", false).await;
        }
        "GET" => {
            let stored = objects.lock().unwrap().get(&path).cloned();
            match stored {
                Some(bytes) => respond(&mut socket, "200 OK", &bytes, false).await,
                None => respond(&mut socket, "404 Not Found", b"", false).await,
            }
        }
        "HEAD" => {
            let found = objects.lock().unwrap().contains_key(&path);
            if found {
                respond(&mut socket, "200 OK", b"", true).await;
            } else {
                respond(&mut socket, "404 Not Found", b"", true).await;
            }
        }
        "DELETE" => {
            let removed = objects.lock().unwrap().remove(&path).is_some();
            if removed {
                respond(&mut socket, "204 No Content", b"", false).await;
            } else {
                respond(&mut socket, "404 Not Found", b"", false).await;
            }
        }
        _ => respond(&mut socket, "400 Bad Request", b"", false).await,
    }
}

async fn read_request(
    socket: &mut TcpStream,
) -> Option<(String, String, BTreeMap<String, String>, Vec<u8>)> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(position) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break position + 4;
        }
        let read = socket.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
    };
    let head = String::from_utf8_lossy(&buffer[..header_end - 4]);
    let mut lines = head.split("\r\n");
    let mut request_line = lines.next()?.split_whitespace();
    let method = request_line.next()?.to_string();
    let path = request_line.next()?.to_string();
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    while buffer.len() < header_end + length {
        let read = socket.read(&mut chunk).await.ok()?;
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
    let end = (header_end + length).min(buffer.len());
    let body = buffer[header_end..end].to_vec();
    Some((method, path, headers, body))
}

async fn respond(socket: &mut TcpStream, status: &str, body: &[u8], head_only: bool) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = socket.write_all(head.as_bytes()).await;
    if !head_only {
        let _ = socket.write_all(body).await;
    }
    let _ = socket.shutdown().await;
}

#[tokio::test]
async fn s3_round_trip_uploads_downloads_and_deletes_with_sigv4() {
    let stub = start_stub().await;
    let config = S3Config::new(
        &stub.endpoint,
        "us-east-1",
        "test-bucket",
        "test-access",
        "test-secret",
    )
    .with_session_token("session-token");
    let service = S3Service::new(config).unwrap();
    let bytes = b"hello from s3";
    let blob = Blob::with_key("uploads/a b+c.txt", "a b+c.txt", "text/plain", bytes);

    assert!(!service.exists(&blob.key).await.unwrap());
    assert!(matches!(
        service.download(&blob.key).await.unwrap_err(),
        Error::NotFound(_)
    ));
    assert!(matches!(
        service.delete(&blob.key).await.unwrap_err(),
        Error::NotFound(_)
    ));

    service.upload(&blob, bytes).await.unwrap();
    assert!(stub
        .objects
        .lock()
        .unwrap()
        .contains_key("/test-bucket/uploads/a%20b%2Bc.txt"));
    assert!(service.exists(&blob.key).await.unwrap());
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

    let seen = stub.requests.lock().unwrap().clone();
    assert_eq!(
        seen.first().map(String::as_str),
        Some("HEAD /test-bucket/uploads/a%20b%2Bc.txt")
    );
    assert!(seen.contains(&"PUT /test-bucket/uploads/a%20b%2Bc.txt".to_string()));
    assert!(seen.contains(&"GET /test-bucket/uploads/a%20b%2Bc.txt".to_string()));
    assert!(seen.contains(&"DELETE /test-bucket/uploads/a%20b%2Bc.txt".to_string()));
    stub.stop();
}

#[tokio::test]
async fn s3_turns_a_forbidden_response_into_an_error_and_invalid_keys_into_400() {
    let stub = start_stub().await;
    let config = S3Config::new(
        &stub.endpoint,
        "us-east-1",
        "test-bucket",
        "wrong-access",
        "test-secret",
    );
    let service = S3Service::new(config).unwrap();
    let blob = Blob::with_key("blob.txt", "blob.txt", "text/plain", b"x");

    assert!(matches!(
        service.upload(&blob, b"x").await.unwrap_err(),
        Error::Forbidden(_)
    ));
    assert!(matches!(
        service.download("../escape").await.unwrap_err(),
        Error::BadRequest(_)
    ));
    stub.stop();
}

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name} to run the live S3 test"))
}

#[tokio::test]
#[ignore = "needs IRON_S3_* variables for a real bucket"]
async fn s3_live_bucket_upload_read_and_delete() {
    let endpoint = env("IRON_S3_ENDPOINT");
    let region = std::env::var("IRON_S3_REGION").unwrap_or_else(|_| "us-east-1".to_string());
    let bucket = env("IRON_S3_BUCKET");
    let access_key_id = env("IRON_S3_ACCESS_KEY_ID");
    let secret_access_key = env("IRON_S3_SECRET_ACCESS_KEY");
    let mut config = S3Config::new(endpoint, region, bucket, access_key_id, secret_access_key)
        .with_path_style(
            std::env::var("IRON_S3_PATH_STYLE")
                .map(|value| value != "0")
                .unwrap_or(true),
        );
    if let Ok(token) = std::env::var("IRON_S3_SESSION_TOKEN") {
        config = config.with_session_token(token);
    }
    let service = S3Service::new(config).unwrap();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the system clock is after the epoch")
        .as_nanos();
    let bytes = b"iron-storage live round trip";
    let blob = Blob::with_key(
        format!("iron-storage-test/{}-{nanos}.txt", std::process::id()),
        "round-trip.txt",
        "text/plain",
        bytes,
    );

    assert!(!service.exists(&blob.key).await.unwrap());
    service.upload(&blob, bytes).await.unwrap();
    assert!(service.exists(&blob.key).await.unwrap());
    assert_eq!(service.download(&blob.key).await.unwrap(), bytes);
    service.delete(&blob.key).await.unwrap();
    assert!(!service.exists(&blob.key).await.unwrap());
}
