//! Dependency-free micro-benchmarks for the hot reload wire boundary.
//!
//! Every request and response crosses the dynamic-library edge as JSON with a
//! base64 body. This measures the real crate — `hotreload::protocol` — not a
//! copy of it, so a change to the codec shows up here.
//!
//! ```text
//! cargo bench -p hotreload-cabi --bench boundary
//! cargo bench -p hotreload-cabi --bench boundary -- --smoke
//! cargo bench -p hotreload-cabi --bench boundary -- --filter decode
//! ```
//!
//! Rows are one codec call each, allocation included, because allocation is
//! part of the cost this harness exists to watch. `copy 18 KiB` is a control:
//! it shows what one memcpy of the same body costs, so a codec row can be read
//! against something other than another codec row.

use std::sync::OnceLock;
use std::time::Instant;

use bytes::Bytes;
use hotreload::protocol::{self, Request, Response};

static FILTER: OnceLock<String> = OnceLock::new();

fn main() {
    let mut smoke = false;
    let mut filter = String::new();
    let mut args = std::env::args().skip(1);
    while let Some(argument) = args.next() {
        match argument.as_str() {
            // Cargo passes this to a custom benchmark even with
            // `harness = false`; it has no meaning for this binary.
            "--bench" => {}
            "--smoke" => smoke = true,
            "--filter" => filter = args.next().unwrap_or_default().to_ascii_lowercase(),
            "-h" | "--help" => {
                println!(
                    "Usage: boundary [--smoke] [--filter <text>]\n\
                     \n\
                     --smoke          tiny iteration counts; not a measurement\n\
                     --filter <text>  only run cases whose name contains the text"
                );
                return;
            }
            other => {
                eprintln!("boundary: unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    let _ = FILTER.set(filter);

    // A smoke run is a correctness check, not a number. Dividing the counts
    // keeps the run short without changing what is measured.
    let scale: u64 = if smoke { 400 } else { 1 };
    let rounds = if smoke { 1 } else { 5 };

    println!("hotreload boundary benchmark");
    println!(
        "platform: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!(
        "mode: {} round(s), iteration scale 1/{scale}{}",
        rounds,
        if smoke {
            " (smoke: not a measurement)"
        } else {
            ""
        }
    );
    println!();
    println!(
        "{:<26} {:>10} {:>9} {:>9} {:>12}",
        "case", "wire B", "body B", "wire/body", "ns/op"
    );

    let get = Request {
        method: "GET".into(),
        uri: "/posts?page=2".into(),
        headers: vec![
            ("accept".into(), "text/html".into()),
            ("accept-encoding".into(), "gzip, br".into()),
            ("user-agent".into(), "boundary-bench/1".into()),
        ],
        body: Bytes::new(),
    };
    let mut post = Request::new("POST", "/posts");
    post.headers = vec![
        ("content-type".into(), "application/json".into()),
        ("content-length".into(), "4096".into()),
    ];
    post.body = Bytes::from(vec![b'a'; 4096]);
    let page = Response {
        status: 200,
        headers: vec![
            ("content-type".into(), "text/html; charset=utf-8".into()),
            ("content-length".into(), "18432".into()),
            ("cache-control".into(), "no-store".into()),
        ],
        body: Bytes::from(vec![b'h'; 18 * 1024]),
    };

    let get_wire = protocol::encode_request(&get).expect("encode GET");
    let post_wire = protocol::encode_request(&post).expect("encode POST");
    let page_wire = protocol::encode_response(&page).expect("encode response");

    let run = |label: &str, wire: usize, body: usize, iters: u64, f: &mut dyn FnMut()| {
        if let Some(filter) = FILTER.get() {
            if !filter.is_empty() && !label.to_ascii_lowercase().contains(filter.as_str()) {
                return;
            }
        }
        let iters = (iters / scale).max(1);
        let nanos = measure(iters, rounds, f);
        let ratio = if body == 0 {
            "—".to_string()
        } else {
            format!("{:.2}", wire as f64 / body as f64)
        };
        println!("{label:<26} {wire:>10} {body:>9} {ratio:>9} {nanos:>12.1}");
    };

    run(
        "encode GET (empty)",
        get_wire.len(),
        0,
        300_000,
        &mut || {
            std::hint::black_box(protocol::encode_request(std::hint::black_box(&get)).unwrap());
        },
    );
    run(
        "decode GET (empty)",
        get_wire.len(),
        0,
        300_000,
        &mut || {
            std::hint::black_box(
                protocol::decode_request(std::hint::black_box(&get_wire)).unwrap(),
            );
        },
    );
    run(
        "encode POST 4 KiB",
        post_wire.len(),
        4096,
        60_000,
        &mut || {
            std::hint::black_box(protocol::encode_request(std::hint::black_box(&post)).unwrap());
        },
    );
    run(
        "decode POST 4 KiB",
        post_wire.len(),
        4096,
        60_000,
        &mut || {
            std::hint::black_box(
                protocol::decode_request(std::hint::black_box(&post_wire)).unwrap(),
            );
        },
    );
    run(
        "encode response 18 KiB",
        page_wire.len(),
        18 * 1024,
        20_000,
        &mut || {
            std::hint::black_box(protocol::encode_response(std::hint::black_box(&page)).unwrap());
        },
    );
    run(
        "decode response 18 KiB",
        page_wire.len(),
        18 * 1024,
        20_000,
        &mut || {
            std::hint::black_box(
                protocol::decode_response(std::hint::black_box(&page_wire)).unwrap(),
            );
        },
    );
    run(
        "trip 4 KiB + 18 KiB",
        post_wire.len() + page_wire.len(),
        4096 + 18 * 1024,
        5_000,
        &mut || {
            let request_wire =
                protocol::encode_request(std::hint::black_box(&post)).expect("encode request");
            let request = protocol::decode_request(std::hint::black_box(&request_wire))
                .expect("decode request");
            let response_wire =
                protocol::encode_response(std::hint::black_box(&page)).expect("encode response");
            let response = protocol::decode_response(std::hint::black_box(&response_wire))
                .expect("decode response");
            std::hint::black_box((request, response));
        },
    );

    let mut copy_target = vec![0u8; page.body.len()];
    run(
        "copy 18 KiB (control)",
        page.body.len(),
        page.body.len(),
        200_000,
        &mut || {
            copy_target.copy_from_slice(std::hint::black_box(&page.body));
            std::hint::black_box(&copy_target);
        },
    );
}

/// Median nanoseconds per call over `rounds` rounds of `iters` calls.
fn measure(iters: u64, rounds: usize, f: &mut dyn FnMut()) -> f64 {
    let mut samples = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        let started = Instant::now();
        for _ in 0..iters {
            f();
        }
        samples.push(started.elapsed().as_nanos() as f64 / iters as f64);
    }
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}
