//! A Tower/Hyper framework fixture for the hot-reload ABI.
//!
//! The host owns the listener. This worker owns a Hyper request/response
//! service and a Tower `oneshot` call, then converts the result to the stable
//! byte envelope. It is the adapter proof that a worker does not need Axum or
//! a framework-specific ABI: any Tower service can sit behind the same exports.
//!
//! Build the `next` feature to get a second, distinct generation for a swap
//! test. A normal edit changes the source instead.

use std::convert::Infallible;
use std::sync::OnceLock;

use hotreload::{Request, Response};
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::header::CONTENT_TYPE;
use hyper::{Request as HyperRequest, Response as HyperResponse, StatusCode};
use tokio::runtime::{Builder, Runtime};
use tower::{service_fn, ServiceExt};

fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("the Hyper fixture runtime")
    })
}

fn title() -> &'static str {
    if cfg!(feature = "next") {
        "hyper tower guest: next"
    } else {
        "hyper tower guest"
    }
}

async fn handle(
    request: HyperRequest<Full<Bytes>>,
) -> Result<HyperResponse<Full<Bytes>>, Infallible> {
    let body = match request.uri().path() {
        "/health" => "hyper tower guest is alive",
        _ => title(),
    };
    let response = HyperResponse::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Full::new(Bytes::from_static(body.as_bytes())))
        .expect("a valid Hyper response");
    Ok(response)
}

fn app(request: Request) -> Response {
    let mut builder = HyperRequest::builder()
        .method(request.method.as_str())
        .uri(request.uri.as_str());
    for (name, value) in &request.headers {
        builder = builder.header(name, value);
    }
    let Ok(hyper_request) = builder.body(Full::new(Bytes::from(request.body))) else {
        return Response::text(400, "the Hyper fixture rejected the request");
    };

    let service = service_fn(handle);
    // The service error is `Infallible`, so a failure cannot be handled here.
    let response = runtime()
        .block_on(service.oneshot(hyper_request))
        .expect("an infallible Tower service");
    let (parts, body) = response.into_parts();
    let body = runtime()
        .block_on(body.collect())
        .expect("an infallible Hyper body");
    let headers = parts
        .headers
        .iter()
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|value| (name.as_str().to_string(), value.to_string()))
        })
        .collect();
    Response {
        status: parts.status.as_u16(),
        headers,
        body: body.to_bytes().to_vec(),
    }
}

hotreload::export_handler!(
    app,
    manifest = hotreload::WorkerManifest {
        schema_version: hotreload::MANIFEST_SCHEMA_VERSION,
        routes: vec![
            hotreload::ManifestRoute::new("GET", "/"),
            hotreload::ManifestRoute::new("GET", "/health"),
        ],
        health: Some(hotreload::ManifestHealth::get("/health")),
        migrations: Vec::new(),
        capabilities: hotreload::ManifestCapabilities {
            stream: true,
            styles: false,
            cancellation: false,
            ..Default::default()
        },
    }
);
