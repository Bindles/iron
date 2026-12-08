//! The macro is part of the public contract, so it is invoked from a separate
//! test crate rather than only testing the hand-written fixture.

use hotreload::protocol;
use hotreload::{Request, Response};

fn app(request: Request) -> Response {
    Response::text(200, format!("{} {}", request.method, request.uri))
}

hotreload::export_handler!(app);

#[test]
fn the_exported_macro_dispatches_a_real_request() {
    let bytes = protocol::encode_request(&Request::new("GET", "/macro")).unwrap();
    // SAFETY: the request points at readable bytes for the call; this is the
    // same contract the host loader uses.
    let buffer = unsafe { hot_reload_dispatch(bytes.as_ptr(), bytes.len()) };
    assert_eq!(buffer.status(), hotreload::guest::STATUS_OK);
    let response =
        protocol::decode_response(unsafe { buffer.bytes() }).expect("macro response is valid");
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"GET /macro");
    // SAFETY: the buffer came from this dispatch and is freed once.
    unsafe { hot_reload_free(buffer) };
}
