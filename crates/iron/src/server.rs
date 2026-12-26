//! The HTTP edge.
//!
//! hyper owns the HTTP implementation and axum owns routing; this module owns
//! the listener policy, translates between axum's types and iron' own
//! [`Request`]/[`Response`], serves `public/`, and renders the error pages.

use std::collections::HashMap;
use std::convert::Infallible;
use std::future::Future;
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flate2::write::GzEncoder;
use flate2::Compression;

use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, Request as AxumRequest};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Semaphore};
use tokio::task::JoinSet;
use tower::ServiceExt as _;

use crate::config::Config;

use crate::controller::Format;
use crate::error::{Error, Result};
use crate::http::{escape_html, HeaderMap, Method, Request, RequestBodyStream, Response, Status};
use crate::time::{days_from_civil, month_number, unix_seconds, UtcTime};

/// Requests larger than this are rejected with 413.
///
/// This is the default for [`to_request`] and
/// [`Config::max_body_bytes`](crate::config::Config::max_body_bytes), which
/// can lower or raise it per application.
/// # Examples
///
/// ```
/// assert_eq!(iron::server::MAX_BODY_BYTES, 8 * 1024 * 1024);
/// ```
pub const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

/// The largest body buffer reserved up front from `Content-Length`.
///
/// A client can declare the full body cap and send nothing, so reserving the
/// declared length would let one idle connection hold 8 MiB. Small bodies
/// still get one exact allocation; larger ones grow as chunks arrive.
const MAX_BODY_PREALLOC: usize = 16 * 1024;

/// An empty in-process body that has not become an axum stream.
///
/// `Application::call` uses this only for an empty body: a mounted axum router
/// still needs a non-empty body to arrive through the real stream. The
/// extension saves the empty body's stream setup and read-back.
#[derive(Clone)]
pub(crate) struct InProcessBody(pub Vec<u8>);

fn body_prealloc(announced: usize, limit: usize) -> usize {
    announced.min(limit).min(MAX_BODY_PREALLOC)
}

/// Convert an axum request into an iron request, reading the body.
/// # Examples
///
/// ```
/// # use std::collections::HashMap;
/// # use iron::server::to_request;
/// # #[tokio::main]
/// # async fn main() -> iron::Result<()> {
/// let axum_request = axum::http::Request::builder()
///     .method("GET")
///     .uri("/posts?page=2")
///     .body(axum::body::Body::empty())
///     .unwrap();
/// let request = to_request(axum_request, &HashMap::new()).await?;
/// assert_eq!(request.path, "/posts");
/// assert_eq!(request.query_string, "page=2");
/// # Ok(())
/// # }
/// ```
pub async fn to_request(
    request: AxumRequest,
    path_params: &HashMap<String, String>,
) -> Result<Request> {
    to_request_with_limit(request, path_params, MAX_BODY_BYTES).await
}

/// Convert an axum request, enforcing a caller's body cap.
///
/// `to_request` is this with [`MAX_BODY_BYTES`], so the public default is
/// unchanged; the application passes its configured
/// [`Config::max_body_bytes`](crate::config::Config::max_body_bytes), or a
/// route's own cap.
///
/// The body is read one chunk at a time and the cap is checked before a chunk
/// is kept, so a body that announces (or simply sends) more than the cap is
/// refused without reading the rest: the first chunk that would cross the
/// limit is the last one pulled. The accepted chunks are still assembled in
/// memory, because [`Request::body`] is a `Vec<u8>` and `Params` parses it as
/// text; there is no disk-spooled body here. A route registered with
/// [`Router::stream_bodies`](crate::router::Router::stream_bodies) uses the
/// internal streaming conversion instead and leaves the body unread.
/// # Examples
///
/// ```
/// # use std::collections::HashMap;
/// # use iron::server::to_request_with_limit;
/// # #[tokio::main]
/// # async fn main() {
/// let axum_request = axum::http::Request::builder()
///     .method("POST")
///     .body(axum::body::Body::from("123456"))
///     .unwrap();
/// // A cap of five bytes refuses the six-byte body.
/// assert!(to_request_with_limit(axum_request, &HashMap::new(), 5)
///     .await
///     .is_err());
/// # }
/// ```
pub async fn to_request_with_limit(
    request: AxumRequest,
    path_params: &HashMap<String, String>,
    limit: usize,
) -> Result<Request> {
    let (parts, body) = read_body_with_limit(request, limit).await?;
    request_from_parts(parts, path_params, body)
}

/// The result of converting a routed request whose method and normalized path
/// the dispatcher already read. An empty or in-process body finishes on the
/// spot; only a route that really streams a body allocates a future.
pub(crate) enum Converted {
    Ready(Result<Request>),
    Pending(std::pin::Pin<Box<dyn std::future::Future<Output = Result<Request>> + Send>>),
}

/// Convert a routed request whose method and normalized path the dispatcher
/// already read. The body still goes through the same cap and streaming
/// path; only the second parse of `parts.method` and the second
/// `normalize_path` scan are skipped.
///
/// The route's captured path parameters are attached by the caller after the
/// constraint check. Until then the request carries none.
pub(crate) fn convert_preparsed(
    request: AxumRequest,
    limit: usize,
    method: Method,
    path: &str,
) -> Converted {
    use axum::body::HttpBody as _;

    let (mut parts, body) = request.into_parts();
    let in_process = parts.extensions.remove::<InProcessBody>();
    let announced = parts
        .headers
        .get(axum::http::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    if let Some(body) = in_process {
        if body.0.len() > limit {
            return Converted::Ready(Err(Error::payload_too_large("request body is too large")));
        }
        return Converted::Ready(request_from_parts_with(
            parts,
            method,
            path.to_owned(),
            body.0,
            Vec::new(),
        ));
    }
    if body.is_end_stream() {
        return Converted::Ready(request_from_parts_with(
            parts,
            method,
            path.to_owned(),
            Vec::new(),
            Vec::new(),
        ));
    }
    let capacity = body_prealloc(announced, limit);
    let path = path.to_owned();
    Converted::Pending(Box::pin(async move {
        let bytes = read_body_stream(body, capacity, limit).await?;
        request_from_parts_with(parts, method, path, bytes, Vec::new())
    }))
}

async fn read_body_with_limit(
    request: AxumRequest,
    limit: usize,
) -> Result<(axum::http::request::Parts, Vec<u8>)> {
    use axum::body::HttpBody as _;

    let (mut parts, body) = request.into_parts();
    let in_process = parts.extensions.remove::<InProcessBody>();

    // A Content-Length header lets a small body start at its final size
    // instead of growing through several reallocations. The reservation is
    // capped: declaring the 8 MiB maximum and sending nothing must not hold
    // an 8 MiB buffer per connection. Larger bodies grow as chunks arrive.
    let announced = parts
        .headers
        .get(axum::http::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    let bytes = if let Some(body) = in_process {
        if body.0.len() > limit {
            return Err(Error::payload_too_large("request body is too large"));
        }
        body.0
    } else if body.is_end_stream() {
        // No body: do not set up a data stream or poll it once.
        Vec::new()
    } else {
        // The streaming read lives in its own boxed future, so an empty
        // request does not carry the stream state in the request future.
        Box::pin(read_body_stream(
            body,
            body_prealloc(announced, limit),
            limit,
        ))
        .await?
    };

    Ok((parts, bytes))
}

async fn read_body_stream(body: Body, capacity: usize, limit: usize) -> Result<Vec<u8>> {
    use futures_util::StreamExt as _;

    let mut bytes = Vec::with_capacity(capacity);
    let mut chunks = body.into_data_stream();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(|error| {
            Error::bad_request(format!("could not read the request body: {error}"))
        })?;
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err(Error::payload_too_large("request body is too large"));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn request_from_parts(
    parts: axum::http::request::Parts,
    path_params: &HashMap<String, String>,
    body: Vec<u8>,
) -> Result<Request> {
    let method = Method::parse(parts.method.as_str())?;
    let path = crate::http::normalize_path(parts.uri.path());
    request_from_parts_with(parts, method, path, body, request_path_params(path_params))
}

fn request_from_parts_with(
    parts: axum::http::request::Parts,
    method: Method,
    path: String,
    body: Vec<u8>,
    path_params: Vec<(String, String)>,
) -> Result<Request> {
    let query_string = parts.uri.query().unwrap_or("").to_string();
    Ok(Request {
        method,
        path,
        query_string,
        headers: HeaderMap::from_axum(parts.headers),
        body,
        path_params,
        remote_addr: parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(address)| address.ip().to_string()),
    })
}

fn request_path_params(path_params: &HashMap<String, String>) -> Vec<(String, String)> {
    if path_params.is_empty() {
        return Vec::new();
    }
    let mut params: Vec<(String, String)> = path_params
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    params.sort();
    params
}

/// Move captured route parameters into the request's sorted list. The caller
/// uses the map for constraints and parameter precedence first, then hands
/// ownership here, so the strings move instead of being cloned a second time.
pub(crate) fn path_params_into_vec(
    mut path_params: HashMap<String, String>,
) -> Vec<(String, String)> {
    let mut params: Vec<(String, String)> = path_params.drain().collect();
    params.sort();
    params
}

/// Convert an axum request without reading its body, for a streaming route
/// whose method and normalized path the dispatcher already read.
///
/// The returned [`RequestBodyStream`] enforces `limit` as the action reads.
/// The request's `body` is empty, so `Params` sees only the query and path;
/// the action reads the body from the context. An in-process test body becomes
/// a one-chunk stream here too. Path parameters are attached after the
/// constraint check, just as in the buffered variant.
pub(crate) fn to_request_streaming_preparsed(
    request: AxumRequest,
    limit: usize,
    method: Method,
    path: &str,
) -> Result<(Request, RequestBodyStream)> {
    let (parts, body) = streaming_parts(request);
    let request = request_from_parts_with(parts, method, path.to_owned(), Vec::new(), Vec::new())?;
    Ok((request, RequestBodyStream::new(body, limit)))
}

fn streaming_parts(request: AxumRequest) -> (axum::http::request::Parts, Body) {
    let (mut parts, body) = request.into_parts();
    let body = match parts.extensions.remove::<InProcessBody>() {
        Some(in_process) => Body::from(in_process.0),
        None => body,
    };
    (parts, body)
}

/// Convert an iron response into an axum response.
///
/// A buffered response is sent as one body, as before. A streamed response
/// becomes axum's `Body::from_stream`, so its chunks leave as they are
/// produced instead of being collected here first. A clone of a streamed
/// response cannot be sent: the one stream is consumed by the first clone to
/// reach this function, and the later clone has an empty body.
/// # Examples
///
/// ```
/// # use iron::prelude::*;
/// # use iron::server::to_response;
/// let axum_response = to_response(Response::text("ok"));
/// assert_eq!(axum_response.status(), 200);
/// assert_eq!(axum_response.headers()["content-length"], "2");
/// ```
pub fn to_response(response: Response) -> axum::response::Response {
    let Response {
        status,
        headers,
        body,
        stream,
    } = response;
    let buffered = stream.is_none();
    // A buffered body has a known length, so the in-process `Application::call`
    // answers with the same `content-length` a socket would. A streamed body
    // is framed by the transport instead. Bodies that must not have one (304,
    // 204) keep their absence.
    let mut headers = headers;
    if buffered && !headers.has_content_length() && status.code() != 304 && status.code() != 204 {
        headers.insert_content_length(body.len());
    }
    let body = match stream.and_then(|stream| stream.take()) {
        Some(stream) => Body::from_stream(futures_util::StreamExt::map(stream, |chunk| {
            chunk
                .map(Bytes::from)
                .map_err(|error| std::io::Error::other(error.message().to_string()))
        })),
        None => Body::from(body),
    };
    // Build the response directly: a builder adds a fallible wrapper and an
    // empty header map that is replaced on the next line.
    let mut response = axum::http::Response::new(body);
    *response.status_mut() = axum::http::StatusCode::from_u16(status.code())
        .unwrap_or(axum::http::StatusCode::INTERNAL_SERVER_ERROR);
    // The header map already holds validated names and values; move it in
    // instead of parsing every name and value again.
    *response.headers_mut() = headers.into_axum();
    response
}

/// Serve a file from `public/`, refusing paths that escape the directory.
///
/// This is the unconditional `GET`: it answers with the file and its
/// validators, which a cache can store. [`serve_public_with`] is the entry
/// point that reads a request's conditional headers and handles `HEAD`.
/// # Examples
///
/// ```no_run
/// # use iron::server::serve_public;
/// # use iron::Status;
/// let response = serve_public(std::path::Path::new("public"), "/app.css");
/// assert_eq!(response.unwrap().status, Status::OK);
/// ```
pub fn serve_public(public: &Path, path: &str) -> Option<Response> {
    serve_public_with(public, Method::Get, &HeaderMap::new(), path)
}

/// Serve a file, honouring conditional GET, `Range`, `Accept-Encoding` and
/// `HEAD`.
///
/// Every answer carries an `ETag` and a `Last-Modified` date, so a client can
/// revalidate with either. A validator that still matches the file answers
/// `304 Not Modified` with both validators, no body and no `content-type` —
/// there is nothing to describe; a conditional GET wins over a `Range`.
/// `HEAD` answers exactly like `GET` with the body dropped, which is what
/// `HEAD` means.
///
/// ## Compression
///
/// The response is encoded with `br` or `gzip` when the request's
/// `Accept-Encoding` allows one and the selected body is at least
/// `MIN_COMPRESS_BYTES`. The best accepted encoding wins by quality
/// value, with `br` preferred on a tie; `gzip;q=0` refuses gzip even when
/// `*` accepts it, and `*` is the fallback only when the encoding is not
/// named. The `ETag` stays the validator of the *uncompressed*
/// representation, so it is the same for both encodings and a cache still
/// revalidates; every answer that could be compressed carries
/// `vary: accept-encoding`, and a `304` carries no `content-encoding`
/// because it has no representation to describe. A full compressed body is
/// memoised by canonical path, strong ETag and coding in a bounded process
/// cache; a range response is not, because its bytes differ from the file's.
///
/// ## Ranges
///
/// A `Range: bytes=…` request is answered with `206 Partial Content`. One
/// range gets its slice and a `content-range`; two or more satisfiable
/// ranges get a `multipart/byteranges` body with one part per range, each
/// part carrying its own `content-type` and `content-range`, and no
/// top-level `content-range`. An unsatisfiable range is `416 Range Not
/// Satisfiable` with `content-range: bytes */…` and no body. A malformed
/// header, a unit other than `bytes`, or more than `MAX_RANGES` (8) ranges is
/// ignored and the whole file is sent, so a header cannot make the server
/// build an unbounded number of parts.
///
/// `If-Range` is honoured: an entity tag is compared strongly and a date
/// against `last-modified`; a validator that does not match, or a
/// malformed one, sends the whole file with `200`. The range is taken from
/// the uncompressed file *before* compression, so a compressed `206`
/// decodes to exactly the requested bytes; a multipart answer is not
/// compressed, because each part already names its own range.
/// # Examples
///
/// ```no_run
/// # use iron::{HeaderMap, Method, server::serve_public_with};
/// let response = serve_public_with(
///     std::path::Path::new("public"),
///     Method::Get,
///     &HeaderMap::new(),
///     "/app.css",
/// );
/// assert!(response.is_some());
/// ```
pub fn serve_public_with(
    public: &Path,
    method: Method,
    request_headers: &HeaderMap,
    path: &str,
) -> Option<Response> {
    // The cached canonical root proves the directory once; a missing or
    // replaced public directory fails there, so do not stat it per request.
    let relative = path.trim_start_matches('/');
    if relative.is_empty() || relative.contains("..") || relative.contains('\0') {
        return None;
    }

    let candidate = public.join(relative);
    let root = canonical_public_root(public)?;
    // In development a browser that reloads immediately after an edit must see
    // the new bytes. Revalidate every request and let the browser revalidate
    // too, instead of hiding an edit behind the cache window or max-age.
    let development = development_environment();
    let (canonical, bytes, etag, modified) = cached_static_file(&root, &candidate, development)?;
    // The cache and the response share one allocation from here on. A full
    // body is a refcount bump, a range is a slice of the same bytes, and a
    // 304 copies nothing.
    let bytes = Bytes::from_owner(bytes);

    let cache_control = if development {
        "no-cache"
    } else {
        "public, max-age=3600"
    };
    let validators = |mut response: Response| {
        response = response
            .with_header("cache-control", cache_control)
            .with_header("etag", etag.clone())
            .with_header("accept-ranges", "bytes");
        if let Some(modified) = modified {
            response = response.with_header("last-modified", http_date(modified));
        }
        append_vary(&mut response.headers, "accept-encoding");
        response
    };

    if is_fresh(request_headers, &etag, modified) {
        return Some(validators(Response::new(Status::NOT_MODIFIED)));
    }

    let requested = if range_matches(request_headers, &etag, modified) {
        requested_range(request_headers, bytes.len())
    } else {
        RangeRequest::None
    };
    if requested == RangeRequest::Unsatisfiable {
        let response = Response::new(Status::from_u16(416).unwrap_or(Status::BAD_REQUEST))
            .with_header("content-range", format!("bytes */{}", bytes.len()));
        return Some(validators(response));
    }

    let content_type = mime_for(&canonical);
    if let RangeRequest::Multiple(ranges) = &requested {
        let (content_type, payload) = multipart_ranges(&bytes, ranges, content_type);
        let mut response = Response::bytes(payload).with_status(Status::PARTIAL_CONTENT);
        response = response.with_header("content-type", content_type);
        response = validators(response);
        response
            .headers
            .insert("content-length", response.body.len().to_string());
        if method == Method::Head {
            response.body = Bytes::new();
        }
        return Some(response);
    }

    let byte_len = bytes.len();
    let (status, payload) = match requested {
        RangeRequest::Valid { start, end } => (Status::PARTIAL_CONTENT, bytes.slice(start..=end)),
        // A full response shares the cache's allocation, so it costs a
        // refcount bump, not a 64 KiB copy; a 304 copies nothing.
        _ => (Status::OK, bytes.clone()),
    };

    let mut response = Response::bytes(payload).with_status(status);
    response = response.with_header("content-type", content_type);
    if let RangeRequest::Valid { start, end } = requested {
        response = response.with_header("content-range", format!("bytes {start}-{end}/{byte_len}"));
    }
    response = validators(response);

    if !response.body.is_empty() && response.body.len() >= MIN_COMPRESS_BYTES {
        if let Some(encoding) = negotiate_encoding(request_headers) {
            // Only a full body may use the content cache. A range response is
            // a different representation, even though its ETag is the file's.
            let compressed = if requested == RangeRequest::None {
                compress_cached(&canonical, &etag, encoding, &response.body)
            } else {
                compress(&response.body, encoding)
            };
            if let Some(compressed) = compressed {
                if compressed.len() < response.body.len() {
                    response.body = compressed;
                    response
                        .headers
                        .insert("content-encoding", encoding.as_str());
                }
            }
        }
    }
    response
        .headers
        .insert("content-length", response.body.len().to_string());

    if method == Method::Head {
        response.body = Bytes::new();
    }
    Some(response)
}

/// Static payloads smaller than this are sent uncompressed: the framing cost
/// is larger than the saving.
const MIN_COMPRESS_BYTES: usize = 256;

/// The content codings a static response can negotiate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Encoding {
    Brotli,
    Gzip,
}

impl Encoding {
    fn as_str(self) -> &'static str {
        match self {
            Encoding::Brotli => "br",
            Encoding::Gzip => "gzip",
        }
    }
}

/// The encoding to use, if one is accepted.
///
/// Quality values decide; `br` wins a tie. A specific quality of zero refuses
/// that encoding even when `*` accepts everything else, because a named coding
/// is more specific than the wildcard.
fn negotiate_encoding(headers: &HeaderMap) -> Option<Encoding> {
    let value = headers.get("accept-encoding")?;
    let mut brotli = None;
    let mut gzip = None;
    let mut wildcard = None;

    for part in value.split(',') {
        let mut pieces = part.split(';');
        let name = pieces.next().unwrap_or("").trim().to_ascii_lowercase();
        let mut quality = 1.0f32;
        for piece in pieces {
            if let Some(raw) = piece.trim().strip_prefix("q=") {
                quality = raw.parse::<f32>().unwrap_or(0.0).clamp(0.0, 1.0);
            }
        }
        match name.as_str() {
            "br" => brotli = Some(quality),
            "gzip" | "x-gzip" => gzip = Some(quality),
            "*" => wildcard = Some(quality),
            _ => {}
        }
    }

    let brotli = brotli.unwrap_or_else(|| wildcard.unwrap_or(0.0));
    let gzip = gzip.unwrap_or_else(|| wildcard.unwrap_or(0.0));
    if brotli <= 0.0 && gzip <= 0.0 {
        return None;
    }
    if brotli >= gzip && brotli > 0.0 {
        Some(Encoding::Brotli)
    } else if gzip > 0.0 {
        Some(Encoding::Gzip)
    } else {
        None
    }
}

/// Compress `bytes`, or `None` if the encoder failed.
/// Compress a static body, reusing a memoised variant for the same bytes.
///
/// Browsers send `Accept-Encoding` on every asset. Recompressing a logo or a
/// stylesheet for each request spends more CPU than reading it. The key is the
/// canonical path, the strong ETag and the coding, so a changed file gets a new
/// entry; the cache is bounded and never grows without limit.
fn compress_cached(path: &Path, etag: &str, encoding: Encoding, bytes: &[u8]) -> Option<Bytes> {
    use std::collections::{HashMap, VecDeque};
    use std::sync::{Mutex, OnceLock};

    const MAX_ENTRIES: usize = 64;
    const MAX_BYTES: usize = 8 * 1024 * 1024;

    type Key = (PathBuf, String, Encoding);
    struct Cache {
        entries: HashMap<Key, Bytes>,
        order: VecDeque<Key>,
        bytes: usize,
    }

    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| {
        Mutex::new(Cache {
            entries: HashMap::new(),
            order: VecDeque::new(),
            bytes: 0,
        })
    });
    let key: Key = (path.to_path_buf(), etag.to_string(), encoding);
    if let Some(cached) = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entries
        .get(&key)
        .cloned()
    {
        return Some(cached);
    }

    let compressed = compress(bytes, encoding)?;
    if compressed.len() < bytes.len() && compressed.len() <= MAX_BYTES {
        let mut guard = cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !guard.entries.contains_key(&key) {
            while guard.entries.len() >= MAX_ENTRIES || guard.bytes + compressed.len() > MAX_BYTES {
                let Some(oldest) = guard.order.pop_front() else {
                    break;
                };
                if let Some(old) = guard.entries.remove(&oldest) {
                    guard.bytes = guard.bytes.saturating_sub(old.len());
                }
            }
            guard.bytes += compressed.len();
            guard.entries.insert(key.clone(), compressed.clone());
            guard.order.push_back(key);
        }
    }
    Some(compressed)
}

fn compress(bytes: &[u8], encoding: Encoding) -> Option<Bytes> {
    match encoding {
        Encoding::Gzip => {
            let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(bytes).ok()?;
            encoder.finish().ok().map(Bytes::from)
        }
        Encoding::Brotli => {
            let mut compressed = Vec::new();
            {
                let mut encoder = brotli::CompressorWriter::new(&mut compressed, 4096, 5, 22);
                encoder.write_all(bytes).ok()?;
                encoder.flush().ok()?;
            }
            Some(Bytes::from(compressed))
        }
    }
}

/// More ranges than this in one `Range` header are ignored: a client cannot
/// make the server allocate one part per comma in an unbounded header.
const MAX_RANGES: usize = 8;

/// One byte range, or the request to ignore it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum RangeRequest {
    /// No `Range` header, or one this handler does not implement.
    None,
    /// One satisfiable byte range, inclusive at both ends.
    Valid { start: usize, end: usize },
    /// Two or more satisfiable ranges, each inclusive at both ends.
    Multiple(Vec<(usize, usize)>),
    /// A syntactically valid range that the file cannot satisfy.
    Unsatisfiable,
}

/// What one `first-last` specification selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RangeSpec {
    Valid { start: usize, end: usize },
    Unsatisfiable,
    Malformed,
}

/// Parse the request's `Range` header against a file of `total` bytes.
///
/// A malformed header, a unit other than `bytes` and a header with more than
/// [`MAX_RANGES`] ranges are ignored (`None`). In a multi-range header, a
/// malformed specification ignores the whole header (a parser cannot know
/// which parts the client meant); unsatisfiable specifications are dropped,
/// and `416` is answered only when none is satisfiable.
fn requested_range(headers: &HeaderMap, total: usize) -> RangeRequest {
    let Some(value) = headers.get("range") else {
        return RangeRequest::None;
    };
    let Some(ranges) = value.trim().strip_prefix("bytes=") else {
        return RangeRequest::None;
    };
    let specs: Vec<&str> = ranges.split(',').map(str::trim).collect();
    if specs.len() > MAX_RANGES {
        return RangeRequest::None;
    }
    if specs.len() == 1 {
        return match one_range(specs[0], total) {
            RangeSpec::Valid { start, end } => RangeRequest::Valid { start, end },
            RangeSpec::Unsatisfiable => RangeRequest::Unsatisfiable,
            RangeSpec::Malformed => RangeRequest::None,
        };
    }

    let mut satisfiable = Vec::new();
    for spec in specs {
        match one_range(spec, total) {
            RangeSpec::Valid { start, end } => satisfiable.push((start, end)),
            RangeSpec::Unsatisfiable => {}
            RangeSpec::Malformed => return RangeRequest::None,
        }
    }
    match satisfiable.len() {
        0 => RangeRequest::Unsatisfiable,
        1 => RangeRequest::Valid {
            start: satisfiable[0].0,
            end: satisfiable[0].1,
        },
        _ => RangeRequest::Multiple(satisfiable),
    }
}

/// Parse one `first-last` specification against a file of `total` bytes.
fn one_range(spec: &str, total: usize) -> RangeSpec {
    if total == 0 {
        return RangeSpec::Unsatisfiable;
    }
    let Some((first, last)) = spec.split_once('-') else {
        return RangeSpec::Malformed;
    };
    let first = first.trim();
    let last = last.trim();
    if first.is_empty() && last.is_empty() {
        return RangeSpec::Malformed;
    }

    if first.is_empty() {
        let Ok(suffix) = last.parse::<u64>() else {
            return RangeSpec::Malformed;
        };
        if suffix == 0 {
            return RangeSpec::Unsatisfiable;
        }
        let take = (suffix as usize).min(total);
        return RangeSpec::Valid {
            start: total - take,
            end: total - 1,
        };
    }

    let Ok(start) = first.parse::<u64>() else {
        return RangeSpec::Malformed;
    };
    if start >= total as u64 {
        return RangeSpec::Unsatisfiable;
    }
    let end = if last.is_empty() {
        total as u64 - 1
    } else {
        let Ok(end) = last.parse::<u64>() else {
            return RangeSpec::Malformed;
        };
        if end < start {
            return RangeSpec::Unsatisfiable;
        }
        end.min(total as u64 - 1)
    };
    RangeSpec::Valid {
        start: start as usize,
        end: end as usize,
    }
}

/// Whether `If-Range` allows the `Range` header to be used.
///
/// An entity tag is compared exactly (strong comparison: a weak tag never
/// matches the strong tag this server sends), and a date is compared against
/// `last-modified`. No `If-Range` means the range is used; a stale or
/// malformed validator means it is not, which sends `200` with the file.
fn range_matches(headers: &HeaderMap, etag: &str, modified: Option<SystemTime>) -> bool {
    let Some(value) = headers.get("if-range") else {
        return true;
    };
    let value = value.trim();
    if value.starts_with('"') || value.starts_with("W/") {
        return value == etag;
    }
    modified
        .map(|modified| http_date(modified) == value)
        .unwrap_or(false)
}

/// A multipart boundary that does not occur in the file.
///
/// A file that contains the delimiter would break the framing, so the
/// boundary is salted until the delimiter is absent. The bytes are already in
/// memory, so this is a scan, not a second read. Kept separate from the body
/// builder so the collision path is testable with a chosen hash.
fn range_boundary(hash: u64, bytes: &[u8]) -> String {
    let mut salt = 0u32;
    loop {
        let boundary = if salt == 0 {
            format!("iron-range-{hash:016x}")
        } else {
            format!("iron-range-{hash:016x}-{salt}")
        };
        let delimiter = format!("--{boundary}");
        if !bytes
            .windows(delimiter.len())
            .any(|window| window == delimiter.as_bytes())
        {
            return boundary;
        }
        salt += 1;
    }
}

/// Build a `multipart/byteranges` body and its content type.
fn multipart_ranges(
    bytes: &[u8],
    ranges: &[(usize, usize)],
    content_type: &str,
) -> (String, Vec<u8>) {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for (start, end) in ranges {
        for byte in start.to_le_bytes().iter().chain(end.to_le_bytes().iter()) {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    let boundary = range_boundary(hash, bytes);
    let mut body = Vec::new();
    for (start, end) in ranges {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Type: {content_type}\r\nContent-Range: bytes {start}-{end}/{}\r\n\r\n",
                bytes.len()
            )
            .as_bytes(),
        );
        body.extend_from_slice(&bytes[*start..=*end]);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (format!("multipart/byteranges; boundary={boundary}"), body)
}

/// Append `accept-encoding` to the response's `vary` headers once.
fn append_vary(headers: &mut HeaderMap, name: &str) {
    let already = headers.get_all("vary").iter().any(|value| {
        value
            .split(',')
            .any(|token| token.trim().eq_ignore_ascii_case(name))
    });
    if !already {
        headers.append("vary", name);
    }
}

/// The canonical public directory, remembered for the next static request.
///
/// `Path::canonicalize` opens every directory in the path. The server serves
/// one public root, so doing it twice per asset was pure overhead. The key is
/// the configured path; each cached file still re-canonicalises its own
/// candidate on every freshness refresh and checks it against this root.
fn canonical_public_root(public: &Path) -> Option<PathBuf> {
    use std::sync::{Mutex, OnceLock};

    static ROOT: OnceLock<Mutex<Option<(PathBuf, PathBuf)>>> = OnceLock::new();
    let cache = ROOT.get_or_init(|| Mutex::new(None));
    let mut guard = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((key, root)) = guard.as_ref() {
        if key == public {
            return Some(root.clone());
        }
    }
    let root = public.canonicalize().ok()?;
    *guard = Some((public.to_path_buf(), root.clone()));
    Some(root)
}

/// A static file held in the bounded process cache.
///
/// The key is the candidate path, and the entry also stores the canonical
/// path that passed the containment check. A fresh hit returns cached bytes
/// without touching the file system. A stale hit canonicalises the candidate
/// again before it opens anything, so a file replaced by a symlink outside
/// `public/` is refused instead of being served from the old path.
struct CachedStatic {
    canonical: PathBuf,
    modified: SystemTime,
    len: u64,
    checked: std::time::Instant,
    etag: String,
    bytes: std::sync::Arc<[u8]>,
}

/// Read a static file through a bounded cache keyed by candidate path,
/// modification time and length.
///
/// A hit costs a refcount bump instead of reading, hashing and allocating the
/// whole file. In production the cache rechecks the path and the file at most
/// once per 500 ms, so an edit or a symlink swap appears within half a second.
/// Within that window it can serve the old inside bytes, never bytes from
/// outside the public root. Development rechecks every request, because a
/// hot-reload swap can arrive immediately after the edit. Files larger than
/// 2 MiB are not cached; the whole cache is capped at 16 MiB and 64 entries.
type StaticFile = (PathBuf, std::sync::Arc<[u8]>, String, Option<SystemTime>);

fn cached_static_file(root: &Path, candidate: &Path, revalidate: bool) -> Option<StaticFile> {
    use std::collections::{HashMap, VecDeque};
    use std::sync::{Arc, Mutex, OnceLock};

    const MAX_ENTRIES: usize = 64;
    const MAX_BYTES: usize = 16 * 1024 * 1024;
    const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
    const RECHECK_AFTER: std::time::Duration = std::time::Duration::from_millis(500);

    struct Cache {
        entries: HashMap<PathBuf, CachedStatic>,
        order: VecDeque<PathBuf>,
        bytes: usize,
    }

    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| {
        Mutex::new(Cache {
            entries: HashMap::new(),
            order: VecDeque::new(),
            bytes: 0,
        })
    });

    let now = std::time::Instant::now();
    {
        let guard = cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = guard.entries.get(candidate) {
            if !revalidate
                && now.duration_since(entry.checked) < RECHECK_AFTER
                && entry.canonical.starts_with(root)
            {
                return Some((
                    entry.canonical.clone(),
                    entry.bytes.clone(),
                    entry.etag.clone(),
                    Some(entry.modified),
                ));
            }
        }
    }

    // The cached path may now point somewhere else. Resolve the candidate
    // again and check containment before any open or read.
    let canonical = candidate.canonicalize().ok()?;
    if !canonical.starts_with(root) || !canonical.is_file() {
        return None;
    }
    let metadata = std::fs::metadata(&canonical).ok()?;
    let len = metadata.len();
    let modified = metadata.modified().ok();
    if let Some(modified) = modified {
        let mut guard = cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = guard.entries.get_mut(candidate) {
            if entry.canonical == canonical && entry.modified == modified && entry.len == len {
                entry.checked = now;
                return Some((
                    canonical,
                    entry.bytes.clone(),
                    entry.etag.clone(),
                    Some(modified),
                ));
            }
        }
    }

    let (bytes, modified) = read_static_file(&canonical)?;
    let etag = etag_for(&bytes);
    let bytes = Arc::<[u8]>::from(bytes);

    if let Some(modified) = modified {
        let len = bytes.len() as u64;
        if len > 0 && len <= MAX_FILE_BYTES && bytes.len() <= MAX_BYTES {
            let mut guard = cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(old) = guard.entries.remove(candidate) {
                guard.bytes = guard.bytes.saturating_sub(old.bytes.len());
                guard.order.retain(|item| item != candidate);
            }
            while guard.entries.len() >= MAX_ENTRIES || guard.bytes + bytes.len() > MAX_BYTES {
                let Some(oldest) = guard.order.pop_front() else {
                    break;
                };
                if let Some(old) = guard.entries.remove(&oldest) {
                    guard.bytes = guard.bytes.saturating_sub(old.bytes.len());
                }
            }
            guard.bytes += bytes.len();
            guard.entries.insert(
                candidate.to_path_buf(),
                CachedStatic {
                    canonical: canonical.clone(),
                    modified,
                    len,
                    checked: now,
                    etag: etag.clone(),
                    bytes: bytes.clone(),
                },
            );
            guard.order.push_back(candidate.to_path_buf());
        }
    }

    Some((canonical, bytes, etag, modified))
}

/// Read a static file and its modification time with one open.
/// Whether a static response must revalidate on every request.
///
/// `iron dev` sets `IRON_DEV`, so an explicit production `IRON_ENV` cannot hide
/// an edit behind a cache window. A process started without either variable is
/// in development, like `Config::from_env`.
fn development_environment() -> bool {
    if std::env::var_os("IRON_DEV").is_some() {
        return true;
    }
    let name = std::env::var("IRON_ENV")
        .or_else(|_| std::env::var("RAILS_ENV"))
        .unwrap_or_default();
    crate::config::Environment::parse(&name).is_development()
}

fn read_static_file(path: &Path) -> Option<(Vec<u8>, Option<SystemTime>)> {
    use std::io::Read;

    let mut file = std::fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    let modified = metadata.modified().ok();
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.read_to_end(&mut bytes).ok()?;
    Some((bytes, modified))
}

/// A strong `ETag` for a file: its length and an FNV-1a hash of its bytes.
///
/// FNV-1a is fixed by its specification, so the value does not drift between
/// compiler versions the way `DefaultHasher` may, and it is a hash of the
/// bytes rather than of the modification time, so a rewrite inside one
/// filesystem timestamp still gets a new validator. It is a cache validator,
/// not a security token: FNV is not cryptographic. The tag is strong because
/// it names these bytes, which is what makes `If-Range` usable with it; a
/// compressed answer carries the same tag for the decoded bytes.
fn etag_for(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("\"{:x}-{hash:x}\"", bytes.len())
}

/// Whether the request already has this version of the file.
fn is_fresh(request_headers: &HeaderMap, etag: &str, modified: Option<SystemTime>) -> bool {
    if let Some(if_none_match) = request_headers.get("if-none-match") {
        // RFC 9110 gives `If-None-Match` precedence over the date.
        return matches_etag(if_none_match, etag);
    }
    let modified = modified.and_then(unix_seconds);
    let (Some(if_modified_since), Some(modified)) =
        (request_headers.get("if-modified-since"), modified)
    else {
        return false;
    };
    match http_date_seconds(if_modified_since) {
        Some(since) => modified <= since,
        None => false,
    }
}

fn matches_etag(header: &str, etag: &str) -> bool {
    header.split(',').map(str::trim).any(|candidate| {
        candidate == "*" || without_weak_prefix(candidate) == without_weak_prefix(etag)
    })
}

fn without_weak_prefix(etag: &str) -> &str {
    etag.strip_prefix("W/").unwrap_or(etag)
}

/// A `SystemTime` as an HTTP date, `Sun, 06 Nov 1994 08:49:37 GMT`.
fn http_date(time: SystemTime) -> String {
    let time = UtcTime::from_unix(unix_seconds(time).unwrap_or(0));
    format!(
        "{}, {:02} {} {} {:02}:{:02}:{:02} GMT",
        time.weekday_abbrev(),
        time.day,
        time.month_abbrev(),
        time.year,
        time.hour,
        time.minute,
        time.second
    )
}

/// Parse an HTTP date into seconds since the Unix epoch.
fn http_date_seconds(value: &str) -> Option<i64> {
    let value = value.trim().strip_suffix(" GMT")?;
    let (_, rest) = value.split_once(", ")?;
    let mut parts = rest.split(' ');
    let day: u32 = parts.next()?.parse().ok()?;
    let month = month_number(parts.next()?)?;
    let year: i64 = parts.next()?.parse().ok()?;
    let mut clock = parts.next()?.split(':');
    let hour: i64 = clock.next()?.parse().ok()?;
    let minute: i64 = clock.next()?.parse().ok()?;
    let second: i64 = clock.next()?.parse().ok()?;
    if !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// A best-effort content type for a static file.
/// # Examples
///
/// ```
/// # use std::path::Path;
/// # use iron::server::mime_for;
/// assert_eq!(mime_for(Path::new("app.css")), "text/css; charset=utf-8");
/// assert_eq!(mime_for(Path::new("app.unknown")), "application/octet-stream");
/// ```
pub fn mime_for(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "html" | "htm" => "text/html; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "pdf" => "application/pdf",
        "wasm" => "application/wasm",
        "map" => "application/json",
        _ => "application/octet-stream",
    }
}

/// The error page, in the format the client asked for.
/// # Examples
///
/// ```
/// # use iron::prelude::*;
/// # use iron::controller::Format;
/// # use iron::server::error_response;
/// let response = error_response(&Error::not_found("missing"), Format::Html, true);
/// assert_eq!(response.status, Status::NOT_FOUND);
/// ```
pub fn error_response(error: &Error, format: Format, show_details: bool) -> Response {
    let status = error.status();
    match format {
        Format::Json => {
            let body = serde_json::json!({
                "error": error.kind(),
                "message": if show_details {
                    error.message().to_string()
                } else {
                    "Something went wrong".to_string()
                },
                "status": status.code(),
            });
            Response::json(&body)
                .unwrap_or_else(|_| Response::new(status))
                .with_status(status)
        }
        Format::Html => {
            Response::html(error_page_html(error, status, show_details)).with_status(status)
        }
        Format::Xml => {
            let message = if show_details {
                error.message()
            } else {
                "Something went wrong"
            };
            let body = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><error><status>{}</status><kind>{}</kind><message>{}</message></error>",
                status.code(),
                escape_html(error.kind()),
                escape_html(message)
            );
            Response::xml(body).with_status(status)
        }
        Format::Text => {
            let message = if show_details {
                error.message()
            } else {
                "Something went wrong"
            };
            Response::text(message).with_status(status)
        }
    }
}

fn error_page_html(error: &Error, status: Status, show_details: bool) -> String {
    let (title, guidance) = match status {
        Status::NOT_FOUND => (
            "Page not found",
            "The page you were looking for does not exist.",
        ),
        Status::UNAUTHORIZED => ("Not authorised", "You need to sign in to continue."),
        Status::FORBIDDEN => ("Forbidden", "You are not allowed to do that."),
        Status::UNPROCESSABLE_ENTITY => (
            "Unprocessable request",
            "The request could not be processed as submitted.",
        ),
        _ if status.is_server_error() => (
            "Something went wrong",
            "The server could not complete this request.",
        ),
        _ => ("Request failed", "The request could not be completed."),
    };

    let detail = if show_details {
        format!(
            "<section class=\"detail\"><p class=\"kind\">{}</p><pre>{}</pre></section>",
            escape_html(error.kind()),
            escape_html(error.message())
        )
    } else {
        String::new()
    };

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{code} — {title}</title>
<style>
  :root {{ color-scheme: light dark; }}
  body {{ margin: 0; min-height: 100vh; display: grid; place-items: center;
         font: 16px/1.55 ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif;
         background: #12100e; color: #f5efe6; }}
  main {{ max-width: 44rem; padding: 3rem 2rem; }}
  .code {{ font: 600 5rem/1 ui-monospace, SFMono-Regular, Menlo, monospace; color: #e2542c; }}
  h1 {{ font-size: 1.6rem; margin: 1rem 0 .5rem; }}
  p {{ color: #b9ab99; margin: 0 0 1rem; }}
  .detail {{ margin-top: 1.5rem; padding: 1rem 1.25rem; border-radius: .6rem;
             background: #1d1915; border: 1px solid #302820; }}
  .kind {{ font-family: ui-monospace, monospace; color: #e2542c; margin-bottom: .5rem; }}
  pre {{ margin: 0; white-space: pre-wrap; word-break: break-word;
         font: 13px/1.5 ui-monospace, SFMono-Regular, Menlo, monospace; color: #e8dccb; }}
</style>
</head>
<body>
<main>
  <div class="code">{code}</div>
  <h1>{title}</h1>
  <p>{guidance}</p>
  {detail}
</main>
</body>
</html>"#,
        code = status.code(),
        title = escape_html(title),
        guidance = escape_html(guidance),
        detail = detail
    )
}

/// Serve `public/` for a GET/HEAD that did not match a route, then 404 in the
/// format the client asked for.
///
/// This is the unconditional form; an application should call
/// [`fallback_with`] so a browser can revalidate a cached file.
/// # Examples
///
/// ```
/// # use std::path::Path;
/// # use iron::prelude::*;
/// # use iron::controller::Format;
/// # use iron::server::fallback;
/// let response = fallback(Path::new("no-such-dir"), Method::Get, "/nope", Format::Html);
/// assert_eq!(response.status, Status::NOT_FOUND);
/// ```
pub fn fallback(public: &Path, method: Method, path: &str, format: Format) -> Response {
    fallback_with(public, method, path, format, &HeaderMap::new())
}

/// [`fallback`], with the request's conditional headers.
/// # Examples
///
/// ```
/// # use std::path::Path;
/// # use iron::prelude::*;
/// # use iron::controller::Format;
/// # use iron::server::fallback_with;
/// let response = fallback_with(
///     Path::new("no-such-dir"),
///     Method::Get,
///     "/nope",
///     Format::Json,
///     &HeaderMap::new(),
/// );
/// assert_eq!(response.content_type(), Some("application/json; charset=utf-8"));
/// ```
pub fn fallback_with(
    public: &Path,
    method: Method,
    path: &str,
    format: Format,
    request_headers: &HeaderMap,
) -> Response {
    fallback_with_details(public, method, path, format, request_headers, false)
}

/// [`fallback_with`], with `show_details` deciding whether the 404 page
/// names the request that missed.
///
/// An application passes `Config::show_exceptions`, so a production 404 does
/// not echo the path or the table a missing record named.
/// # Examples
///
/// ```
/// # use std::path::Path;
/// # use iron::prelude::*;
/// # use iron::controller::Format;
/// # use iron::server::fallback_with_details;
/// let response = fallback_with_details(
///     Path::new("no-such-dir"),
///     Method::Get,
///     "/nope",
///     Format::Html,
///     &HeaderMap::new(),
///     false,
/// );
/// assert_eq!(response.status, Status::NOT_FOUND);
/// // A production 404 does not echo the path that missed.
/// assert!(!response.body_string().contains("/nope"));
/// ```
pub fn fallback_with_details(
    public: &Path,
    method: Method,
    path: &str,
    format: Format,
    request_headers: &HeaderMap,
    show_details: bool,
) -> Response {
    if matches!(method, Method::Get | Method::Head) {
        if let Some(response) = serve_public_with(public, method, request_headers, path) {
            return response;
        }
    }
    let error = Error::not_found(format!("No route matches {method} {path}"));
    let mut response = error_response(&error, format, show_details);
    if method == Method::Head {
        // HEAD answers with the GET headers. The error page is buffered, so
        // record its length before dropping the body; otherwise a HEAD 404
        // would advertise `content-length: 0` while GET sends the page.
        response
            .headers
            .insert("content-length", response.body.len().to_string());
        response.body.clear();
    }
    response
}

/// Serve a router with explicit connection limits and graceful shutdown.
///
/// The listener stays owned by the caller, so this function is also usable by
/// a host that binds before it starts logging. The policy comes from
/// [`Config`]: header-read timeout, header buffer cap, connection cap and
/// maximum connection age. A connection over the cap is accepted and closed;
/// an accept error is logged by the server and does not stop the listener.
///
/// The future completes after the shutdown signal and the connection drain.
/// A connection that is still open after [`Config::drain_timeout`] is aborted.
///
/// # Errors
///
/// Returns a server error only if the accept loop itself cannot continue.
/// A per-connection I/O error is not a server error.
pub async fn serve(router: axum::Router, listener: TcpListener, config: &Config) -> Result<()> {
    serve_with_shutdown(router, listener, config, shutdown_signal()).await
}

/// [`serve`] with a caller-supplied shutdown future.
///
/// This is the form a test or an embedded host uses. The future is awaited on
/// a helper task; when it completes, the server starts draining for at most
/// [`Config::drain_timeout`].
pub async fn serve_with_shutdown<F>(
    router: axum::Router,
    listener: TcpListener,
    config: &Config,
    shutdown: F,
) -> Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    serve_with_shutdown_and_drain(router, listener, config, shutdown, DrainState::new()).await
}

/// A cloneable flag that is true while the server is draining.
///
/// [`Application::mount_health`](crate::Application::mount_health) uses it to
/// answer `GET /ready` with 503 while in-flight requests finish. The flag turns
/// true when the shutdown signal arrives and stays true until the process
/// exits.
///
/// # Examples
///
/// ```
/// use iron::server::DrainState;
/// let drain = DrainState::new();
/// assert!(!drain.is_draining());
/// drain.begin();
/// assert!(drain.is_draining());
/// ```
#[derive(Debug, Clone, Default)]
pub struct DrainState {
    draining: Arc<AtomicBool>,
}

impl DrainState {
    /// A new state that is not draining.
    pub fn new() -> Self {
        Self::default()
    }

    /// Mark the server as draining.
    pub fn begin(&self) {
        self.draining.store(true, Ordering::SeqCst);
    }

    /// Whether the drain has started.
    pub fn is_draining(&self) -> bool {
        self.draining.load(Ordering::SeqCst)
    }
}

/// [`serve_with_shutdown`] with the shared [`DrainState`] exposed to the
/// router.
///
/// This is the form [`Application::run`](crate::Application::run) uses. On
/// shutdown the server marks `drain`, stops keep-alive on existing connections
/// while they finish their in-flight request, and keeps accepting short-lived
/// connections so `GET /ready` (503) and `GET /health` (200) can answer while
/// draining. New connections accepted during drain serve one request and
/// close. When no connection remains, or when [`Config::drain_timeout`]
/// expires, the server aborts what is left and returns.
pub async fn serve_with_shutdown_and_drain<F>(
    router: axum::Router,
    listener: TcpListener,
    config: &Config,
    shutdown: F,
    drain: DrainState,
) -> Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    let permits =
        (config.max_connections > 0).then(|| Arc::new(Semaphore::new(config.max_connections)));
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (drain_tx, mut drain_rx) = watch::channel(false);
    tokio::spawn(async move {
        shutdown.await;
        let _ = drain_tx.send(true);
    });

    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            changed = drain_rx.changed() => {
                // A closed watch means the shutdown task went away; either
                // way the server must start draining.
                let _ = changed;
                drain.begin();
                let _ = shutdown_tx.send(true);
                break;
            }
            accepted = listener.accept() => {
                let (stream, peer) = match accepted {
                    Ok(accepted) => accepted,
                    Err(error) => {
                        // A transient accept failure (for example, a client
                        // that resets before accept returns) must not stop a
                        // long-lived server. A short pause avoids a hot loop
                        // if the listener is in a persistent error state.
                        eprintln!("iron: accept failed: {error}");
                        tokio::time::sleep(Duration::from_millis(10)).await;
                        continue;
                    }
                };
                let Some(permit) = connection_permit(&permits) else {
                    // The cap is the point: drop this connection without
                    // touching the listener or the clients already served.
                    drop(stream);
                    continue;
                };
                let router = router.clone();
                let config = config.clone();
                let connection_shutdown = shutdown_rx.clone();
                connections.spawn(async move {
                    let _permit = permit;
                    // A client reset or an HTTP parse error belongs to this
                    // connection. The listener and the other connections keep
                    // running; a development server does not need a log line
                    // for every browser that closes a socket.
                    let _ = serve_connection(
                        stream,
                        peer,
                        router,
                        &config,
                        Some(connection_shutdown),
                        true,
                    )
                    .await;
                });
            }
        }
    }

    // Drain with a bound. Existing connections were told to finish their
    // in-flight request and close; health probes can still arrive on
    // short-lived connections so a load balancer sees `/ready` flip to 503.
    let deadline = tokio::time::sleep(config.drain_timeout);
    tokio::pin!(deadline);
    while !connections.is_empty() {
        tokio::select! {
            _ = &mut deadline => {
                connections.abort_all();
                break;
            }
            accepted = listener.accept() => {
                let (stream, peer) = match accepted {
                    Ok(accepted) => accepted,
                    Err(error) => {
                        eprintln!("iron: accept failed while draining: {error}");
                        tokio::time::sleep(Duration::from_millis(10)).await;
                        continue;
                    }
                };
                let Some(permit) = connection_permit(&permits) else {
                    drop(stream);
                    continue;
                };
                let router = router.clone();
                let config = config.clone();
                connections.spawn(async move {
                    let _permit = permit;
                    // One request per connection while draining: a probe
                    // cannot hold the drain open with keep-alive.
                    let _ =
                        serve_connection(stream, peer, router, &config, None, false).await;
                });
            }
            _ = connections.join_next() => {}
        }
    }
    connections.shutdown().await;
    Ok(())
}

fn connection_permit(
    permits: &Option<Arc<Semaphore>>,
) -> Option<Option<tokio::sync::OwnedSemaphorePermit>> {
    match permits {
        Some(permits) => Arc::clone(permits).try_acquire_owned().ok().map(Some),
        None => Some(None),
    }
}

async fn serve_connection(
    stream: TcpStream,
    peer: SocketAddr,
    router: axum::Router,
    config: &Config,
    shutdown: Option<watch::Receiver<bool>>,
    keep_alive: bool,
) -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
    stream.set_nodelay(true)?;
    let io = TokioIo::new(stream);
    let service = service_fn(move |mut request: hyper::Request<Incoming>| {
        let router = router.clone();
        async move {
            request.extensions_mut().insert(ConnectInfo(peer));
            let request = request.map(Body::new);
            let response = router
                .oneshot(request)
                .await
                .unwrap_or_else(|never| match never {});
            Ok::<_, Infallible>(response)
        }
    });

    let mut builder = auto::Builder::new(TokioExecutor::new());
    {
        let mut http1 = builder.http1();
        http1
            .timer(TokioTimer::new())
            .max_buf_size(config.max_header_bytes.max(8 * 1024))
            .keep_alive(keep_alive);
        if !config.header_read_timeout.is_zero() {
            http1.header_read_timeout(config.header_read_timeout);
        }
    }

    let connection = builder.serve_connection_with_upgrades(io, service);
    tokio::pin!(connection);

    // A connection accepted during drain serves one request and closes; it is
    // the path that lets /ready and /health answer while old requests finish.
    let Some(mut shutdown) = shutdown else {
        connection.await?;
        return Ok(());
    };

    // A receiver cloned after the signal would otherwise miss it: a fresh
    // watch receiver starts at the current value. Check the value once, then
    // wait for a later change.
    if *shutdown.borrow() {
        connection.as_mut().graceful_shutdown();
        connection.await?;
        return Ok(());
    }

    let shutdown_wait = async {
        if *shutdown.borrow() {
            return;
        }
        // A closed sender means the shutdown task went away; treat that as a
        // shutdown too, so a failed helper cannot leave the socket open.
        let _ = shutdown.changed().await;
    };
    let max_age = config.max_connection_age;
    if max_age.is_zero() {
        tokio::select! {
            result = &mut connection => result?,
            _ = shutdown_wait => {
                // Stop keep-alive without cutting off a request that is already
                // in flight. The connection ends after that response.
                connection.as_mut().graceful_shutdown();
                connection.await?;
            }
        }
    } else {
        let lifetime = connection_lifetime(max_age);
        tokio::select! {
            result = &mut connection => result?,
            _ = shutdown_wait => {
                connection.as_mut().graceful_shutdown();
                connection.await?;
            }
            _ = tokio::time::sleep(lifetime) => {
                // Stop keep-alive without cutting off a request that is already
                // in flight. The connection ends after that response.
                connection.as_mut().graceful_shutdown();
                connection.await?;
            }
        }
    }
    Ok(())
}

/// Subtract a small deterministic-from-the-clock jitter from the configured
/// age, so a fleet does not close every long-lived connection in one wave.
fn connection_lifetime(max: Duration) -> Duration {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos())
        .unwrap_or(0);
    let jitter_ms = u64::from(nanos % 1_000);
    max.saturating_sub(Duration::from_millis(jitter_ms))
}

/// Wait for SIGINT or SIGTERM so in-flight requests can finish.
///
/// Windows has no SIGTERM; Ctrl-C (and Ctrl-Break where the console delivers
/// it as an interrupt) is the supported signal there. On Unix both signals
/// stop the accept loop, which is what a container runtime sends on deploy.
/// # Examples
///
/// ```no_run
/// # #[tokio::main]
/// # async fn main() {
/// iron::server::shutdown_signal().await;
/// # }
/// ```
pub async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut terminate = match signal(SignalKind::terminate()) {
            Ok(signal) => signal,
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
                return;
            }
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read as _;
    use std::time::UNIX_EPOCH;
    use tokio::io::AsyncReadExt as _;

    #[test]
    fn mime_types_cover_the_common_assets() {
        assert_eq!(mime_for(Path::new("a.css")), "text/css; charset=utf-8");
        assert_eq!(
            mime_for(Path::new("a.js")),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(mime_for(Path::new("a.svg")), "image/svg+xml");
        assert_eq!(mime_for(Path::new("a.unknown")), "application/octet-stream");
    }

    #[test]
    fn body_preallocation_is_bounded_by_a_small_constant() {
        assert_eq!(body_prealloc(1024, MAX_BODY_BYTES), 1024);
        assert_eq!(
            body_prealloc(MAX_BODY_BYTES, MAX_BODY_BYTES),
            MAX_BODY_PREALLOC
        );
        assert_eq!(body_prealloc(MAX_BODY_BYTES, 5), 5);
    }

    #[test]
    fn error_pages_hide_details_in_production() {
        let error = Error::internal("database exploded");
        let public = error_response(&error, Format::Html, false);
        assert_eq!(public.status, Status::INTERNAL_SERVER_ERROR);
        assert!(!public.body_string().contains("database exploded"));

        // A client error is not a licence to disclose details in production:
        // a missing record's message names the table and the id.
        let missing = error_response(
            &Error::not_found("Couldn't find Post with 'id'=1"),
            Format::Html,
            false,
        );
        assert_eq!(missing.status, Status::NOT_FOUND);
        assert!(!missing.body_string().contains("Post with 'id'"));

        let shown = error_response(&error, Format::Html, true);
        assert!(shown.body_string().contains("database exploded"));
    }

    #[test]
    fn json_errors_are_structured() {
        let error = Error::not_found("Couldn't find Post with 'id'=1");
        let response = error_response(&error, Format::Json, true);
        assert_eq!(
            response.content_type(),
            Some("application/json; charset=utf-8")
        );
        let body: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(body["status"], 404);
        assert_eq!(body["error"], "not_found");
        assert_eq!(body["message"], "Couldn't find Post with 'id'=1");
    }

    #[test]
    fn xml_errors_are_structured_and_escaped() {
        let error = Error::not_found("Couldn't find <Post> with 'id'=1 & 2");
        let response = error_response(&error, Format::Xml, true);
        assert_eq!(
            response.content_type(),
            Some("application/xml; charset=utf-8")
        );
        let body = response.body_string();
        assert!(body.starts_with("<?xml version=\"1.0\""));
        assert!(body.contains("<status>404</status>"));
        assert!(body.contains("<kind>not_found</kind>"));
        assert!(body.contains("Couldn&#39;t find &lt;Post&gt; with &#39;id&#39;=1 &amp; 2"));

        let hidden = error_response(&Error::internal("secret detail"), Format::Xml, false);
        assert!(!hidden.body_string().contains("secret detail"));
        assert!(hidden.body_string().contains("Something went wrong"));
    }

    #[test]
    fn text_errors_are_plain_text() {
        let response = error_response(&Error::not_found("no such post"), Format::Text, true);
        assert_eq!(response.status, Status::NOT_FOUND);
        assert_eq!(response.content_type(), Some("text/plain; charset=utf-8"));
        assert_eq!(response.body_string(), "no such post");

        let hidden = error_response(&Error::internal("secret detail"), Format::Text, false);
        assert_eq!(hidden.body_string(), "Something went wrong");
    }

    #[tokio::test]
    async fn a_streamed_response_yields_its_chunks_in_order() {
        let chunks = futures_util::stream::iter(vec![
            Ok(b"one".to_vec()),
            Ok(b"two".to_vec()),
            Ok(b"three".to_vec()),
        ]);
        let response = Response::stream(chunks).with_header("content-type", "text/plain");
        let axum_response = to_response(response);
        assert_eq!(axum_response.headers()["content-type"], "text/plain");
        assert!(axum_response.headers().get("content-length").is_none());

        let body = axum::body::to_bytes(axum_response.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(&body[..], b"onetwothree");
    }

    #[test]
    fn static_files_are_served_and_traversal_is_refused() {
        let root =
            std::env::temp_dir().join(format!("iron-public-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("app.css"), "body{}").unwrap();

        let response = serve_public(&root, "/app.css").unwrap();
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.content_type(), Some("text/css; charset=utf-8"));
        assert_eq!(response.body_string(), "body{}");

        assert!(serve_public(&root, "/../Cargo.toml").is_none());
        assert!(serve_public(&root, "/missing.css").is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn static_cache_reuses_bytes_and_refreshes_a_changed_file() {
        let root =
            std::env::temp_dir().join(format!("iron-cache-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("app.css"), "body{}").unwrap();

        let first = serve_public(&root, "/app.css").unwrap();
        let second = serve_public(&root, "/app.css").unwrap();
        assert_eq!(first.body_string(), "body{}");
        assert_eq!(second.body_string(), "body{}");
        assert_eq!(first.headers.get("cache-control"), Some("no-cache"));

        // Development revalidates every request, so a change in length misses
        // even on a file system with coarse timestamps.
        std::fs::write(root.join("app.css"), "body{color:red}").unwrap();
        let changed = serve_public(&root, "/app.css").unwrap();
        assert_eq!(changed.body_string(), "body{color:red}");
        assert_ne!(first.headers.get("etag"), changed.headers.get("etag"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_swap_cannot_serve_outside_public() {
        use std::os::unix::fs::symlink;

        let root = public_root();
        std::fs::write(root.join("app.css"), "inside").unwrap();
        let outside = std::env::temp_dir().join(format!(
            "iron-outside-{}.txt",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::write(&outside, "secret").unwrap();

        let inside = serve_public(&root, "/app.css").unwrap();
        assert_eq!(inside.body_string(), "inside");

        // Replace the file with a link outside the root. The refresh must
        // canonicalise the candidate again and refuse it; serving the old
        // inside bytes would be stale but safe, serving the outside file would
        // break the containment promise.
        std::fs::remove_file(root.join("app.css")).unwrap();
        symlink(&outside, root.join("app.css")).unwrap();

        let swapped = serve_public(&root, "/app.css");
        assert!(
            swapped.is_none(),
            "a symlink outside public/ must not be served"
        );

        let _ = std::fs::remove_dir_all(root);
        let _ = std::fs::remove_file(outside);
    }

    #[test]
    fn fallback_404s_with_a_page_or_json() {
        let response = fallback(Path::new("no-such-dir"), Method::Get, "/nope", Format::Html);
        assert_eq!(response.status, Status::NOT_FOUND);
        assert!(response.body_string().contains("Page not found"));

        let json = fallback(Path::new("no-such-dir"), Method::Get, "/nope", Format::Json);
        assert_eq!(json.content_type(), Some("application/json; charset=utf-8"));

        let xml = fallback(Path::new("no-such-dir"), Method::Get, "/nope", Format::Xml);
        assert_eq!(xml.status, Status::NOT_FOUND);
        assert_eq!(xml.content_type(), Some("application/xml; charset=utf-8"));

        let text = fallback(Path::new("no-such-dir"), Method::Get, "/nope", Format::Text);
        assert_eq!(text.status, Status::NOT_FOUND);
        assert_eq!(text.content_type(), Some("text/plain; charset=utf-8"));
    }

    #[test]
    fn responses_keep_duplicate_set_cookie_headers() {
        let mut response = Response::ok();
        response.headers.append("set-cookie", "a=1; Path=/");
        response.headers.append("set-cookie", "b=2; Path=/");
        let axum_response = to_response(response);
        let cookies: Vec<&str> = axum_response
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect();
        assert_eq!(cookies, vec!["a=1; Path=/", "b=2; Path=/"]);
    }

    fn public_root() -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("iron-public-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn http_dates_are_written_and_parsed_the_same_way() {
        let epoch = UNIX_EPOCH + std::time::Duration::from_secs(784_111_777);
        let written = http_date(epoch);
        assert_eq!(written, "Sun, 06 Nov 1994 08:49:37 GMT");
        assert_eq!(http_date_seconds(&written), Some(784_111_777));
        assert_eq!(http_date_seconds("not a date"), None);
        assert_eq!(http_date_seconds("Sun, 06 Nov 1994 08:49:37 PST"), None);
    }

    #[test]
    fn conditional_get_answers_304_when_the_validator_matches() {
        let root = public_root();
        std::fs::write(root.join("app.css"), "body{}").unwrap();

        let fresh = serve_public(&root, "/app.css").unwrap();
        let etag = fresh.headers.get("etag").unwrap().to_string();
        let last_modified = fresh.headers.get("last-modified").unwrap().to_string();
        assert!(etag.starts_with('"'));
        assert!(last_modified.ends_with(" GMT"));

        let mut headers = HeaderMap::new();
        headers.insert("if-none-match", etag.clone());
        let cached = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
        assert_eq!(cached.status, Status::NOT_MODIFIED);
        assert_eq!(cached.headers.get("etag"), Some(etag.as_str()));
        assert_eq!(
            cached.headers.get("last-modified"),
            Some(last_modified.as_str())
        );
        assert!(cached.body.is_empty());
        // A 304 has no body, so it has nothing to describe.
        assert!(cached.headers.get("content-type").is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn conditional_get_answers_200_when_the_validator_is_stale() {
        let root = public_root();
        std::fs::write(root.join("app.css"), "body{}").unwrap();

        let mut headers = HeaderMap::new();
        headers.insert("if-none-match", "W/\"stale\"");
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.body_string(), "body{}");
        assert_eq!(response.content_type(), Some("text/css; charset=utf-8"));

        // `*` matches whatever the current validator is.
        let mut headers = HeaderMap::new();
        headers.insert("if-none-match", "*");
        assert_eq!(
            serve_public_with(&root, Method::Get, &headers, "/app.css")
                .unwrap()
                .status,
            Status::NOT_MODIFIED
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn if_modified_since_answers_304_until_the_date_is_stale() {
        let root = public_root();
        std::fs::write(root.join("app.css"), "body{}").unwrap();

        let mut headers = HeaderMap::new();
        headers.insert("if-modified-since", "Fri, 01 Jan 2100 00:00:00 GMT");
        let cached = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
        assert_eq!(cached.status, Status::NOT_MODIFIED);

        // A date before the file was written is a miss.
        let mut headers = HeaderMap::new();
        headers.insert("if-modified-since", "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(
            serve_public_with(&root, Method::Get, &headers, "/app.css")
                .unwrap()
                .status,
            Status::OK
        );

        // `If-None-Match` wins over the date: a stale tag is a hit.
        let mut headers = HeaderMap::new();
        headers.insert("if-modified-since", "Fri, 01 Jan 2100 00:00:00 GMT");
        headers.insert("if-none-match", "W/\"stale\"");
        assert_eq!(
            serve_public_with(&root, Method::Get, &headers, "/app.css")
                .unwrap()
                .status,
            Status::OK
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn head_keeps_the_headers_and_drops_the_body() {
        let root = public_root();
        std::fs::write(root.join("app.css"), "body{}").unwrap();

        let response =
            serve_public_with(&root, Method::Head, &HeaderMap::new(), "/app.css").unwrap();
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.content_type(), Some("text/css; charset=utf-8"));
        assert!(response.headers.get("etag").is_some());
        assert!(response.body.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn head_on_an_unknown_path_is_a_404_without_a_body() {
        let response = fallback_with(
            Path::new("no-such-dir"),
            Method::Head,
            "/nope",
            Format::Html,
            &HeaderMap::new(),
        );
        assert_eq!(response.status, Status::NOT_FOUND);
        assert_eq!(response.content_type(), Some("text/html; charset=utf-8"));
        assert!(response.body.is_empty());
    }

    /// A compressible file well over the compression threshold.
    fn large_file() -> String {
        "abcdefghij".repeat(400)
    }

    fn write_large(root: &Path) -> String {
        let body = large_file();
        std::fs::write(root.join("app.css"), &body).unwrap();
        body
    }

    fn accepting(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("accept-encoding", value);
        headers
    }

    fn decoding(encoding: &str, body: &[u8]) -> Vec<u8> {
        let mut decoded = Vec::new();
        match encoding {
            "gzip" => {
                flate2::read::GzDecoder::new(body)
                    .read_to_end(&mut decoded)
                    .unwrap();
            }
            "br" => {
                brotli::Decompressor::new(body, 4096)
                    .read_to_end(&mut decoded)
                    .unwrap();
            }
            other => panic!("unexpected encoding {other}"),
        }
        decoded
    }

    fn has_vary(response: &Response, token: &str) -> bool {
        response.headers.get_all("vary").iter().any(|value| {
            value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case(token))
        })
    }

    #[test]
    fn gzip_compresses_a_large_static_file() {
        let root = public_root();
        let body = write_large(&root);
        let headers = accepting("gzip");
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();

        assert_eq!(response.status, Status::OK);
        assert_eq!(response.headers.get("content-encoding"), Some("gzip"));
        assert_eq!(response.content_type(), Some("text/css; charset=utf-8"));
        assert_eq!(decoding("gzip", &response.body), body.as_bytes());
        assert_eq!(
            response.headers.get("content-length"),
            Some(response.body.len().to_string().as_str())
        );
        assert!(has_vary(&response, "accept-encoding"));
        assert!(response.headers.get("etag").unwrap().starts_with('"'));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn brotli_is_preferred_when_both_are_accepted() {
        let root = public_root();
        let body = write_large(&root);
        let headers = accepting("gzip, br");
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();

        assert_eq!(response.headers.get("content-encoding"), Some("br"));
        assert_eq!(decoding("br", &response.body), body.as_bytes());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn quality_values_choose_the_encoding() {
        let root = public_root();
        let body = write_large(&root);
        let headers = accepting("br;q=0.5, gzip;q=1");
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();

        assert_eq!(response.headers.get("content-encoding"), Some("gzip"));
        assert_eq!(decoding("gzip", &response.body), body.as_bytes());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_zero_quality_refuses_an_encoding() {
        let root = public_root();
        let body = write_large(&root);

        // A named zero beats the wildcard, so this accepts gzip only.
        let headers = accepting("br;q=0, *;q=1");
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
        assert_eq!(response.headers.get("content-encoding"), Some("gzip"));
        assert_eq!(decoding("gzip", &response.body), body.as_bytes());

        let headers = accepting("gzip;q=0, br;q=0");
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
        assert!(response.headers.get("content-encoding").is_none());
        assert_eq!(response.body_string(), body);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn small_files_and_unknown_encodings_are_not_compressed() {
        let root = public_root();
        std::fs::write(root.join("app.css"), "body{}").unwrap();

        let headers = accepting("gzip, br");
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
        assert!(response.headers.get("content-encoding").is_none());
        assert_eq!(response.body_string(), "body{}");

        let body = write_large(&root);
        // Use a second path: the first file is inside the 500 ms freshness
        // window, and this test is about the encoding, not invalidation.
        std::fs::rename(root.join("app.css"), root.join("large.css")).unwrap();
        let headers = accepting("deflate");
        let response = serve_public_with(&root, Method::Get, &headers, "/large.css").unwrap();
        assert!(response.headers.get("content-encoding").is_none());
        assert_eq!(response.body_string(), body);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_304_ignores_accept_encoding() {
        let root = public_root();
        write_large(&root);
        let fresh = serve_public(&root, "/app.css").unwrap();
        let etag = fresh.headers.get("etag").unwrap().to_string();

        let mut headers = accepting("gzip, br");
        headers.insert("if-none-match", etag.clone());
        let cached = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
        assert_eq!(cached.status, Status::NOT_MODIFIED);
        assert_eq!(cached.headers.get("etag"), Some(etag.as_str()));
        assert!(cached.headers.get("content-encoding").is_none());
        assert!(cached.headers.get("content-type").is_none());
        assert!(cached.body.is_empty());
        assert!(has_vary(&cached, "accept-encoding"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_range_returns_exactly_the_requested_bytes() {
        let root = public_root();
        let body = write_large(&root);
        let mut headers = HeaderMap::new();
        headers.insert("range", "bytes=10-19");
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();

        assert_eq!(response.status, Status::PARTIAL_CONTENT);
        assert_eq!(response.body, body.as_bytes()[10..=19].to_vec());
        assert_eq!(
            response.headers.get("content-range"),
            Some(format!("bytes 10-19/{}", body.len()).as_str())
        );
        assert_eq!(response.headers.get("accept-ranges"), Some("bytes"));
        assert_eq!(response.content_type(), Some("text/css; charset=utf-8"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn suffix_and_open_ranges_are_accepted() {
        let root = public_root();
        let body = write_large(&root);

        let mut headers = HeaderMap::new();
        headers.insert("range", "bytes=-10");
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
        assert_eq!(response.status, Status::PARTIAL_CONTENT);
        assert_eq!(response.body, body.as_bytes()[body.len() - 10..].to_vec());

        let mut headers = HeaderMap::new();
        headers.insert("range", "bytes=100-");
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
        assert_eq!(response.body, body.as_bytes()[100..].to_vec());

        // A suffix longer than the file is the whole file.
        let mut headers = HeaderMap::new();
        headers.insert("range", "bytes=-999999");
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
        assert_eq!(response.body, body.as_bytes());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_unsatisfiable_range_answers_416() {
        let root = public_root();
        let body = write_large(&root);
        let mut headers = HeaderMap::new();
        headers.insert("range", "bytes=999999-");
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();

        assert_eq!(response.status.code(), 416);
        assert!(response.body.is_empty());
        assert_eq!(
            response.headers.get("content-range"),
            Some(format!("bytes */{}", body.len()).as_str())
        );
        assert!(response.headers.get("content-type").is_none());

        // A range whose last byte precedes its first selects nothing.
        let mut headers = HeaderMap::new();
        headers.insert("range", "bytes=9-3");
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
        assert_eq!(response.status.code(), 416);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn malformed_ranges_send_the_whole_file() {
        let root = public_root();
        let body = write_large(&root);
        for range in ["items=0-1", "bytes=abc", "bytes=0-1,zz"] {
            let mut headers = HeaderMap::new();
            headers.insert("range", range);
            let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
            assert_eq!(response.status, Status::OK, "range {range}");
            assert_eq!(response.body, body.as_bytes(), "range {range}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn multiple_ranges_are_multipart_byteranges() {
        let root = public_root();
        let body = write_large(&root);
        let mut headers = HeaderMap::new();
        headers.insert("range", "bytes=0-3,10-13,20-24");
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();

        assert_eq!(response.status, Status::PARTIAL_CONTENT);
        let content_type = response.headers.get("content-type").unwrap();
        let boundary = content_type
            .strip_prefix("multipart/byteranges; boundary=")
            .expect("a multipart answer names its boundary");
        assert!(
            response.headers.get("content-range").is_none(),
            "the parts carry content-range, not the whole body"
        );

        let bytes = body.as_bytes();
        let text = String::from_utf8(response.body.to_vec()).unwrap();
        for (start, end) in [(0usize, 3usize), (10, 13), (20, 24)] {
            let part = format!(
                "--{boundary}\r\nContent-Type: text/css; charset=utf-8\r\nContent-Range: bytes {start}-{end}/{}\r\n\r\n{}",
                bytes.len(),
                std::str::from_utf8(&bytes[start..=end]).unwrap()
            );
            assert!(text.contains(&part), "part {start}-{end} in {text}");
        }
        assert!(text.ends_with(&format!("--{boundary}--\r\n")));
        let length = response.body.len().to_string();
        assert_eq!(
            response.headers.get("content-length"),
            Some(length.as_str())
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn if_range_applies_to_multiple_ranges() {
        let root = public_root();
        let body = write_large(&root);
        let etag = serve_public(&root, "/app.css")
            .unwrap()
            .headers
            .get("etag")
            .unwrap()
            .to_string();

        let mut headers = HeaderMap::new();
        headers.insert("range", "bytes=0-3,10-13");
        headers.insert("if-range", etag.as_str());
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
        assert_eq!(response.status, Status::PARTIAL_CONTENT);

        let mut headers = HeaderMap::new();
        headers.insert("range", "bytes=0-3,10-13");
        headers.insert("if-range", "\"stale\"");
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.body, body.as_bytes());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_range_boundary_is_salted_when_the_file_contains_it() {
        let payload =
            b"prefix --iron-range-0000000000000001 and --iron-range-0000000000000001-1 suffix";
        let boundary = range_boundary(1, payload);

        assert_eq!(boundary, "iron-range-0000000000000001-2");
        let delimiter = format!("--{boundary}");
        assert!(!payload
            .windows(delimiter.len())
            .any(|window| window == delimiter.as_bytes()));
    }

    #[test]
    fn a_range_header_past_the_cap_is_ignored() {
        let root = public_root();
        let body = write_large(&root);
        let mut range = String::from("bytes=");
        for index in 0..=MAX_RANGES {
            if index > 0 {
                range.push(',');
            }
            range.push_str(&format!("{}-{}", index * 2, index * 2 + 1));
        }
        let mut headers = HeaderMap::new();
        headers.insert("range", range.as_str());
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();

        assert_eq!(response.status, Status::OK);
        assert_eq!(response.body, body.as_bytes());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn if_range_accepts_a_matching_etag_or_date_and_refuses_a_stale_one() {
        let root = public_root();
        let body = write_large(&root);
        let fresh = serve_public(&root, "/app.css").unwrap();
        let etag = fresh.headers.get("etag").unwrap().to_string();
        let last_modified = fresh.headers.get("last-modified").unwrap().to_string();

        for validator in [etag.clone(), last_modified.clone()] {
            let mut headers = HeaderMap::new();
            headers.insert("range", "bytes=0-3");
            headers.insert("if-range", validator.as_str());
            let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
            assert_eq!(response.status, Status::PARTIAL_CONTENT, "{validator}");
            assert_eq!(response.body, body.as_bytes()[..4].to_vec());
        }

        for validator in ["\"stale\"", "Sun, 06 Nov 1994 08:49:37 GMT"] {
            let mut headers = HeaderMap::new();
            headers.insert("range", "bytes=0-3");
            headers.insert("if-range", validator);
            let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
            assert_eq!(response.status, Status::OK, "{validator}");
            assert_eq!(response.body, body.as_bytes(), "{validator}");
        }

        // Strong comparison: the weak form of the same tag does not match.
        let weak = format!("W/{etag}");
        let mut headers = HeaderMap::new();
        headers.insert("range", "bytes=0-3");
        headers.insert("if-range", weak.as_str());
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.body, body.as_bytes());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn head_with_a_range_keeps_206_and_drops_the_body() {
        let root = public_root();
        let body = write_large(&root);
        let mut headers = HeaderMap::new();
        headers.insert("range", "bytes=0-9");
        let response = serve_public_with(&root, Method::Head, &headers, "/app.css").unwrap();

        assert_eq!(response.status, Status::PARTIAL_CONTENT);
        assert_eq!(
            response.headers.get("content-range"),
            Some(format!("bytes 0-9/{}", body.len()).as_str())
        );
        assert!(response.body.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_compressed_range_decodes_to_the_same_slice() {
        let root = public_root();
        let body = write_large(&root);
        // Prime the full-body compression cache first. A range keeps the
        // file's ETag but is a different representation, so it must not get
        // the cached full body back.
        let full = serve_public_with(&root, Method::Get, &accepting("gzip"), "/app.css").unwrap();
        assert_eq!(decoding("gzip", &full.body), body.as_bytes());

        let mut headers = accepting("gzip");
        headers.insert("range", "bytes=0-499");
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();

        assert_eq!(response.status, Status::PARTIAL_CONTENT);
        assert_eq!(response.headers.get("content-encoding"), Some("gzip"));
        assert_eq!(decoding("gzip", &response.body), body.as_bytes()[..500]);
        assert_eq!(
            response.headers.get("content-range"),
            Some(format!("bytes 0-499/{}", body.len()).as_str())
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_conditional_get_wins_over_a_range() {
        let root = public_root();
        write_large(&root);
        let fresh = serve_public(&root, "/app.css").unwrap();
        let etag = fresh.headers.get("etag").unwrap().to_string();

        let mut headers = HeaderMap::new();
        headers.insert("if-none-match", etag.clone());
        headers.insert("range", "bytes=0-9");
        let response = serve_public_with(&root, Method::Get, &headers, "/app.css").unwrap();
        assert_eq!(response.status, Status::NOT_MODIFIED);
        assert_eq!(response.headers.get("etag"), Some(etag.as_str()));
        assert!(response.body.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_caller_can_lower_the_body_cap() {
        fn request(bytes: usize) -> AxumRequest {
            axum::http::Request::builder()
                .method("POST")
                .uri("/")
                .body(Body::from(vec![b'x'; bytes]))
                .unwrap()
        }

        let params = HashMap::new();
        let at = to_request_with_limit(request(8), &params, 8).await.unwrap();
        assert_eq!(at.body.len(), 8);

        let over = to_request_with_limit(request(9), &params, 8)
            .await
            .unwrap_err();
        assert_eq!(over.status(), Status::PAYLOAD_TOO_LARGE);
        assert_eq!(over.kind(), "payload_too_large");

        // `to_request` keeps the public eight mebibyte default.
        let defaulted = to_request(request(9), &params).await.unwrap();
        assert_eq!(defaulted.body.len(), 9);
    }

    #[tokio::test]
    async fn an_over_cap_body_stops_at_the_first_extra_chunk() {
        use futures_util::StreamExt as _;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let pulled = Arc::new(AtomicUsize::new(0));
        let counter = pulled.clone();
        let chunks = futures_util::stream::iter(vec![
            Ok::<_, std::io::Error>(axum::body::Bytes::from(vec![b'x'; 5])),
            Ok(axum::body::Bytes::from(vec![b'x'; 5])),
            Ok(axum::body::Bytes::from(vec![b'x'; 5])),
        ])
        .inspect(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        let request = AxumRequest::builder()
            .method("POST")
            .uri("/")
            .body(Body::from_stream(chunks))
            .unwrap();

        let error = to_request_with_limit(request, &HashMap::new(), 8)
            .await
            .unwrap_err();
        assert_eq!(error.status(), Status::PAYLOAD_TOO_LARGE);
        assert_eq!(
            pulled.load(Ordering::SeqCst),
            2,
            "the third chunk was never pulled"
        );
    }

    async fn start_loopback(
        config: Config,
    ) -> (
        SocketAddr,
        tokio::sync::oneshot::Sender<()>,
        tokio::task::JoinHandle<()>,
    ) {
        use axum::routing::get;

        let router = axum::Router::new().route("/", get(|| async { "ok" }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            serve_with_shutdown(router, listener, &config, async {
                let _ = stopped.await;
            })
            .await
            .unwrap();
        });
        (address, stop, server)
    }

    async fn read_response(stream: &mut TcpStream) -> Vec<u8> {
        let mut data = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            if let Some(head) = data.windows(4).position(|window| window == b"\r\n\r\n") {
                let body_start = head + 4;
                let text = String::from_utf8_lossy(&data[..head]);
                let length = text.lines().find_map(|line| {
                    line.split_once(':')
                        .filter(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                });
                if let Some(length) = length {
                    if data.len() >= body_start + length {
                        return data;
                    }
                }
            }
            let read = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buffer))
                .await
                .expect("the server answers")
                .expect("read the response");
            if read == 0 {
                return data;
            }
            data.extend_from_slice(&buffer[..read]);
        }
    }

    #[tokio::test]
    async fn a_slow_header_is_closed_by_the_header_timeout() {
        use tokio::io::AsyncWriteExt as _;

        let config = Config::new("header-timeout-test")
            .with_header_read_timeout(Duration::from_millis(150))
            .with_max_connections(4)
            .with_max_connection_age(Duration::ZERO);
        let (address, stop, server) = start_loopback(config).await;

        let mut stream = TcpStream::connect(address).await.unwrap();
        stream
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n")
            .await
            .unwrap();
        let mut buffer = [0u8; 256];
        let read = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buffer))
            .await
            .expect("the header timeout closes the connection")
            .expect("read the timeout result");
        assert!(
            read == 0 || String::from_utf8_lossy(&buffer[..read]).starts_with("HTTP/"),
            "a partial header must not produce a normal response: {read} bytes"
        );

        let _ = stop.send(());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn the_connection_cap_drops_new_connections_and_releases_the_slot() {
        use tokio::io::AsyncWriteExt as _;

        let config = Config::new("connection-cap-test")
            .with_header_read_timeout(Duration::from_secs(5))
            .with_max_connections(1)
            .with_max_connection_age(Duration::ZERO);
        let (address, stop, server) = start_loopback(config).await;

        let mut first = TcpStream::connect(address).await.unwrap();
        first
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: keep-alive\r\n\r\n")
            .await
            .unwrap();
        let response = read_response(&mut first).await;
        assert!(
            String::from_utf8_lossy(&response).contains("200 OK"),
            "the first connection is served"
        );

        let mut second = TcpStream::connect(address).await.unwrap();
        second
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        let mut buffer = [0u8; 256];
        let read = tokio::time::timeout(Duration::from_secs(2), second.read(&mut buffer))
            .await
            .expect("the capped connection ends");
        match read {
            Ok(0) => {}
            // Windows reports the close as a reset. Both outcomes mean the
            // server dropped the over-cap connection without serving it.
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => {}
            Ok(read) => panic!("a capped connection was served {read} bytes"),
            Err(error) => panic!("unexpected capped-connection error: {error}"),
        }

        drop(first);
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut third = TcpStream::connect(address).await.unwrap();
        third
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let response = read_response(&mut third).await;
        assert!(
            String::from_utf8_lossy(&response).contains("200 OK"),
            "the slot is released after the first connection closes"
        );

        let _ = stop.send(());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn shutdown_closes_an_idle_keep_alive_connection() {
        use tokio::io::AsyncWriteExt as _;

        let config = Config::new("shutdown-drain-test")
            .with_header_read_timeout(Duration::from_secs(5))
            .with_max_connections(4)
            .with_max_connection_age(Duration::ZERO);
        let (address, stop, server) = start_loopback(config).await;

        let mut stream = TcpStream::connect(address).await.unwrap();
        stream
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: keep-alive\r\n\r\n")
            .await
            .unwrap();
        let response = read_response(&mut stream).await;
        assert!(
            String::from_utf8_lossy(&response).contains("200 OK"),
            "the keep-alive connection is served before the shutdown"
        );

        let _ = stop.send(());
        let mut buffer = [0u8; 64];
        let closed = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buffer))
            .await
            .expect("the shutdown closes the idle connection");
        match closed {
            Ok(0) => {}
            // A reset is also a closed socket; Windows uses it for a prompt
            // close of a keep-alive connection.
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => {}
            Ok(read) => panic!("the idle connection stayed open and sent {read} bytes"),
            Err(error) => panic!("unexpected shutdown read error: {error}"),
        }

        tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .expect("the server task returns after the drain")
            .unwrap();
    }
}
