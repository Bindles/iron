//! A2-07: bounded shutdown and drain over a real socket.
//!
//! These tests use the same path as `Application::run`: a built router with
//! mounted `/health` and `/ready`, the shared `DrainState`, and
//! `serve_with_shutdown_and_drain` with a short configured drain budget.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::routing::get;
use iron::config::Environment;
use iron::prelude::*;
use iron::server::{serve_with_shutdown_and_drain, DrainState};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, Notify};

fn slow_router(started: Arc<Notify>, release: Option<Arc<Notify>>, hold: Duration) -> axum::Router {
    axum::Router::new().route(
        "/slow",
        get(move || {
            let started = started.clone();
            let release = release.clone();
            async move {
                started.notify_one();
                if let Some(release) = release {
                    release.notified().await;
                } else {
                    tokio::time::sleep(hold).await;
                }
                "finished"
            }
        }),
    )
}

fn test_config(drain_timeout: Duration) -> Config {
    Config::new("drain-test")
        .with_environment(Environment::Test)
        .with_drain_timeout(drain_timeout)
}

async fn start_server(
    config: Config,
    router: axum::Router,
    drain: DrainState,
) -> (
    std::net::SocketAddr,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, stopped) = oneshot::channel();
    let server = tokio::spawn(async move {
        serve_with_shutdown_and_drain(
            router,
            listener,
            &config,
            async move {
                let _ = stopped.await;
            },
            drain,
        )
        .await
    });
    (address, stop, server)
}

async fn write_get(stream: &mut TcpStream, path: &str, keep_alive: bool) {
    let connection = if keep_alive { "keep-alive" } else { "close" };
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: {connection}\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
}

async fn read_response(stream: &mut TcpStream) -> String {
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
                    return String::from_utf8_lossy(&data).into_owned();
                }
            }
        }
        let read = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buffer))
            .await
            .expect("the server answers")
            .expect("read the response");
        if read == 0 {
            return String::from_utf8_lossy(&data).into_owned();
        }
        data.extend_from_slice(&buffer[..read]);
    }
}

async fn http_get(address: std::net::SocketAddr, path: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(address).await.unwrap();
    write_get(&mut stream, path, false).await;
    let response = read_response(&mut stream).await;
    let status = response
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or_else(|| panic!("missing status line in {response:?}"));
    (status, response)
}

async fn wait_for_drain(drain: &DrainState) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while !drain.is_draining() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("shutdown starts the drain");
}

#[tokio::test]
async fn drain_answers_ready_503_and_health_200_while_a_slow_request_finishes() {
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let config = test_config(Duration::from_secs(2));
    let mut app = Application::with_config(config.clone()).unwrap();
    app.mount_health();
    app.mount(slow_router(
        started.clone(),
        Some(release.clone()),
        Duration::ZERO,
    ));
    let drain = app.drain_state();
    let (address, stop, server) = start_server(config, app.build_router(), drain.clone()).await;

    let mut slow = TcpStream::connect(address).await.unwrap();
    write_get(&mut slow, "/slow", true).await;
    tokio::time::timeout(Duration::from_secs(2), started.notified())
        .await
        .expect("the slow handler starts before shutdown");

    let _ = stop.send(());
    wait_for_drain(&drain).await;

    let (ready_status, ready_body) = http_get(address, "/ready").await;
    assert_eq!(ready_status, 503, "ready body: {ready_body}");
    assert!(ready_body.contains("draining"));

    let (health_status, health_body) = http_get(address, "/health").await;
    assert_eq!(health_status, 200, "health body: {health_body}");
    assert!(health_body.contains("\"status\":\"healthy\""));

    release.notify_one();
    let response = read_response(&mut slow).await;
    assert!(
        response.starts_with("HTTP/1.1 200"),
        "the in-flight request completes: {response:?}"
    );
    assert!(response.contains("finished"));

    tokio::time::timeout(Duration::from_secs(2), server)
        .await
        .expect("the server exits after the in-flight request finishes")
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn drain_aborts_a_slow_request_when_the_budget_expires() {
    let started = Arc::new(Notify::new());
    let config = test_config(Duration::from_millis(150));
    let mut app = Application::with_config(config.clone()).unwrap();
    app.mount_health();
    app.mount(slow_router(started.clone(), None, Duration::from_secs(10)));
    let drain = app.drain_state();
    let (address, stop, server) = start_server(config, app.build_router(), drain.clone()).await;

    let mut slow = TcpStream::connect(address).await.unwrap();
    write_get(&mut slow, "/slow", true).await;
    tokio::time::timeout(Duration::from_secs(2), started.notified())
        .await
        .expect("the slow handler starts before shutdown");

    let signalled = Instant::now();
    let _ = stop.send(());
    wait_for_drain(&drain).await;
    let outcome = tokio::time::timeout(Duration::from_secs(2), server)
        .await
        .expect("the server exits when the drain budget expires");
    let elapsed = signalled.elapsed();
    outcome.unwrap().unwrap();

    assert!(
        elapsed >= Duration::from_millis(100),
        "the server must wait for the budget before forcing exit: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_millis(1200),
        "the server must exit at the budget, not wait for the slow request: {elapsed:?}"
    );

    let mut buffer = [0u8; 128];
    match tokio::time::timeout(Duration::from_secs(1), slow.read(&mut buffer)).await {
        Ok(Ok(0)) => {}
        Ok(Err(error)) if error.kind() == std::io::ErrorKind::ConnectionReset => {}
        Ok(Ok(read)) => assert!(
            !String::from_utf8_lossy(&buffer[..read]).contains("200 OK"),
            "the aborted request must not return a successful response"
        ),
        Ok(Err(error)) => panic!("unexpected aborted-request error: {error}"),
        Err(_) => panic!("the aborted connection stayed open"),
    }
}
