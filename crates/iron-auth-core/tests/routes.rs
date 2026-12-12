//! Every route in `conformance/routes.json` answers in the Rust core.
//!
//! The list is one file shared with the Go runner and contains only routes both
//! ports mount. This test mounts the neutral core directly, so it checks the
//! route table an adapter inherits rather than the adapter's catch-all. The
//! assertion is deliberately about existence: a route that is not mounted
//! answers `404`, while a mounted route answers with a defined page, redirect or
//! refusal. Field-level behavior is the job of `conformance/vectors.json`.

use std::path::PathBuf;
use std::sync::Arc;

use http::Method;
use iron_auth_core::{Auth, AuthConfig, CookieConfig, MemorySession, MemoryStore, RequestData};
use serde_json::Value;

#[tokio::test]
async fn every_contract_route_answers_in_rust() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/routes.json");
    let data = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    let document: Value = serde_json::from_str(&data)
        .unwrap_or_else(|error| panic!("parse {}: {error}", path.display()));
    let routes = document["routes"].as_array().expect("routes array");
    assert!(!routes.is_empty(), "the route contract is empty");

    let store = Arc::new(MemoryStore::new());
    let auth = Auth::new(store, AuthConfig::default(), CookieConfig::default())
        .expect("build the auth service");

    let mut checked = 0;
    for route in routes {
        let method = match route["method"].as_str().expect("method") {
            "GET" => Method::GET,
            "POST" => Method::POST,
            other => panic!("route contract names unsupported method {other}"),
        };
        let path = route["path"].as_str().expect("path");
        let expect: Vec<u16> = route["expect"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|code| {
                code.as_u64()
                    .expect("status code is a number")
                    .try_into()
                    .expect("status code fits u16")
            })
            .collect();

        let mut session = MemorySession::new();
        let reply = auth
            .handle(RequestData::new(method.clone(), path), &mut session)
            .await;
        let status = reply.status.as_u16();

        assert_ne!(
            status, 404,
            "{method} {path} is in the contract but the Rust core does not mount it"
        );
        assert!(
            status < 500,
            "{method} {path} answered {status}; a mounted route must not fail the server"
        );
        if !expect.is_empty() {
            assert!(
                expect.contains(&status),
                "{method} {path} answered {status}; the contract allows {expect:?}"
            );
        }
        checked += 1;
    }

    println!("rust route contract: {checked} shared routes checked");
    assert_eq!(checked, 17, "the shared route contract has 17 routes");
}
