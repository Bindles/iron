//! Deterministic fuzzing of the wire codec and the guest dispatch boundary.
//!
//! No fuzzing crate and no nightly toolchain: a fixed PRNG makes every run
//! identical, so a failure is reproducible from the seed printed in the
//! message. The property is narrow on purpose. For every byte string:
//!
//! * `decode_request` and `decode_response` return `Ok` or `Err`, never panic;
//! * a decoded response always has a status in `100..=599`;
//! * a decoded body never exceeds the 32 MiB cap;
//! * the guest's exported `hot_reload_dispatch` always returns a status, never
//!   a null pointer with a non-zero length, and never a body that is not a
//!   response when it reports success.
//!
//! The oversized declared body is tested once, not in every iteration: a
//! 44.8 MB base64 field decodes to 33.6 MB, which is over the cap and is
//! refused by the length check.

use std::mem;

use hotreload::guest::{STATUS_BAD_REQUEST, STATUS_BAD_RESPONSE, STATUS_OK, STATUS_PANIC};
use hotreload::protocol::{self, MAX_BODY_BYTES};
use hotreload::{Request, Response};

/// Inputs for the decode loop.
const ITERATIONS: usize = 20_000;
/// Corrupt inputs for the guest dispatch loop.
const DISPATCH_ITERATIONS: usize = 2_000;
/// 44,800,000 base64 characters decode to 33,600,000 bytes, over the cap.
const HUGE_BODY_CHARS: usize = 44_800_000;

fn app(request: Request) -> Response {
    Response::text(200, format!("{} {}", request.method, request.uri))
}

// The real export surface, not a direct call to `dispatch`: this is the path a
// worker library takes. The macro emits `hot_reload_dispatch` and
// `hot_reload_free` into this test crate.
hotreload::export_handler!(app);

/// xorshift64*, so the corpus is identical on every machine and every run.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed | 1)
    }

    fn next(&mut self) -> u64 {
        let mut value = self.0;
        value ^= value >> 12;
        value ^= value << 25;
        value ^= value >> 27;
        self.0 = value;
        value.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// A value in `0..bound`. `bound` must be non-zero.
    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }

    fn byte(&mut self) -> u8 {
        (self.next() >> 24) as u8
    }
}

/// One structural mutation. The cases map to the ways a real payload breaks:
/// a flipped byte, a truncation, an insertion, a deletion, pure noise, deep
/// nesting, a dropped range, and a repeated key.
fn mutate(rng: &mut Rng, seed: &[u8]) -> Vec<u8> {
    let mut bytes = seed.to_vec();
    match rng.below(8) {
        0 => {
            if bytes.is_empty() {
                bytes.push(rng.byte());
            } else {
                let index = rng.below(bytes.len());
                bytes[index] ^= 1 << rng.below(8);
            }
        }
        1 => {
            let cut = rng.below(bytes.len() + 1);
            bytes.truncate(cut);
        }
        2 => {
            let index = rng.below(bytes.len() + 1);
            let byte = rng.byte();
            bytes.insert(index, byte);
        }
        3 => {
            if !bytes.is_empty() {
                let index = rng.below(bytes.len());
                bytes.remove(index);
            }
        }
        4 => {
            let len = rng.below(96);
            bytes = (0..len).map(|_| rng.byte()).collect();
        }
        5 => {
            bytes.extend_from_slice(b"[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[");
        }
        6 => {
            let start = rng.below(bytes.len() + 1);
            let room = bytes.len() - start;
            let len = rng.below(room + 1);
            bytes.drain(start..start + len);
        }
        _ => {
            let index = rng.below(bytes.len() + 1);
            let extra = b"\"body\":\"A\",";
            bytes.splice(index..index, extra.iter().copied());
        }
    }
    bytes
}

/// A JSON request whose declared body is over the cap.
fn declared_huge_request() -> Vec<u8> {
    let mut json = String::with_capacity(HUGE_BODY_CHARS + 64);
    json.push_str("{\"method\":\"POST\",\"uri\":\"/\",\"headers\":[],\"body\":\"");
    json.extend(std::iter::repeat_n('A', HUGE_BODY_CHARS));
    json.push_str("\"}");
    json.into_bytes()
}

#[test]
fn decoding_random_bytes_never_panics() {
    let request_seed =
        protocol::encode_request(&Request::new("GET", "/posts?page=2")).expect("seed request");
    let mut response_seed = Response::text(201, "created");
    response_seed
        .headers
        .push(("location".into(), "/posts/1".into()));
    let response_seed = protocol::encode_response(&response_seed).expect("seed response");

    let mut rng = Rng::new(0x5eed_0001_0000_0001);
    let mut accepted = 0usize;
    let mut refused = 0usize;
    let mut huge_refused = 0usize;

    for iteration in 0..ITERATIONS {
        // Every ten thousandth input is the declared 33.6 MB body. Cloning it
        // more often would only measure the allocator.
        let bytes = if iteration == 0 || iteration == ITERATIONS / 2 {
            declared_huge_request()
        } else {
            let seed = if iteration % 3 == 0 {
                &response_seed
            } else {
                &request_seed
            };
            mutate(&mut rng, seed)
        };

        match protocol::decode_request(&bytes) {
            Ok(request) => {
                assert!(
                    request.body.len() <= MAX_BODY_BYTES,
                    "iteration {iteration}: decoded request body over the cap"
                );
                accepted += 1;
            }
            Err(_) => {
                refused += 1;
                if bytes.len() > MAX_BODY_BYTES {
                    huge_refused += 1;
                }
            }
        }

        match protocol::decode_response(&bytes) {
            Ok(response) => {
                assert!(
                    (100..=599).contains(&response.status),
                    "iteration {iteration}: decoded status {}",
                    response.status
                );
                assert!(
                    response.body.len() <= MAX_BODY_BYTES,
                    "iteration {iteration}: decoded response body over the cap"
                );
                // A decoded response is always encodable again: the status and
                // the body are the only fields the encoder validates.
                protocol::encode_response(&response).unwrap_or_else(|error| {
                    panic!("iteration {iteration}: a decoded response did not re-encode: {error}")
                });
                accepted += 1;
            }
            Err(_) => refused += 1,
        }
    }

    assert_eq!(
        huge_refused, 2,
        "the over-cap body must be refused both times"
    );
    println!(
        "decode corpus: {ITERATIONS} inputs, {accepted} accepted, {refused} refused, \
         {huge_refused} over-cap bodies refused"
    );
}

#[test]
fn a_guest_survives_a_corrupt_dispatch() {
    let request_seed = protocol::encode_request(&Request::new("GET", "/")).expect("seed");
    let response_seed = protocol::encode_response(&Response::text(200, "hello")).expect("seed");
    let mut rng = Rng::new(0x5eed_0002_0000_0002);
    let mut accepted = 0usize;
    let mut bad_request = 0usize;
    let mut other_status = 0usize;

    for iteration in 0..DISPATCH_ITERATIONS {
        let bytes = if iteration == DISPATCH_ITERATIONS - 1 {
            // A null pointer with a length is a host bug the guest must
            // survive without reading it.
            let buffer = unsafe { hot_reload_dispatch(std::ptr::null(), 1) };
            assert_eq!(buffer.status(), STATUS_BAD_REQUEST);
            unsafe { hot_reload_free(buffer) };
            continue;
        } else if iteration % 4 == 0 {
            mutate(&mut rng, &response_seed)
        } else {
            mutate(&mut rng, &request_seed)
        };

        // SAFETY: `bytes` is a live slice for this call; the guest copies the
        // request and returns a buffer owned by this test crate.
        let buffer = unsafe { hot_reload_dispatch(bytes.as_ptr(), bytes.len()) };
        let status = buffer.status();

        // `Buffer` is `#[repr(C)]` and its size is asserted in the crate's
        // tests. Reading the parts through a matching layout is how a host
        // performs the same defensive check before copying.
        let raw: RawBuffer = unsafe { mem::transmute_copy(&buffer) };
        assert!(
            !(raw.ptr.is_null() && raw.len != 0),
            "iteration {iteration}: null pointer with length {}",
            raw.len
        );
        assert_eq!(raw.status, status, "iteration {iteration}: buffer status");
        assert!(
            raw.cap >= raw.len,
            "iteration {iteration}: capacity {} is below length {}",
            raw.cap,
            raw.len
        );
        assert!(
            matches!(
                status,
                STATUS_OK | STATUS_BAD_REQUEST | STATUS_BAD_RESPONSE | STATUS_PANIC
            ),
            "iteration {iteration}: unknown dispatch status {status}"
        );

        if status == STATUS_OK {
            // SAFETY: a successful dispatch returns readable bytes until free.
            let body = unsafe { buffer.bytes() };
            let response = protocol::decode_response(body).unwrap_or_else(|error| {
                panic!("iteration {iteration}: OK status with an invalid response: {error}")
            });
            assert!(
                (100..=599).contains(&response.status),
                "iteration {iteration}: response status {}",
                response.status
            );
            accepted += 1;
        } else {
            assert!(
                unsafe { buffer.bytes() }.is_empty(),
                "iteration {iteration}: failed dispatch carried a body"
            );
            if status == STATUS_BAD_REQUEST {
                bad_request += 1;
            } else {
                other_status += 1;
            }
        }

        // SAFETY: the buffer came from this dispatch and is freed once.
        unsafe { hot_reload_free(buffer) };
    }

    assert!(
        bad_request > DISPATCH_ITERATIONS / 2,
        "most corrupt inputs must be refused: {bad_request}"
    );
    assert!(
        accepted > 0,
        "a mutated valid request must still succeed sometimes"
    );
    println!(
        "dispatch corpus: {DISPATCH_ITERATIONS} inputs, {accepted} accepted, \
         {bad_request} bad requests, {other_status} other statuses"
    );
}

#[test]
fn a_declared_body_over_the_cap_is_refused() {
    let started = std::time::Instant::now();
    let bytes = declared_huge_request();
    let error = protocol::decode_request(&bytes).expect_err("over-cap body must be refused");
    assert!(
        matches!(error, protocol::CodecError::BodyTooLarge { .. }),
        "unexpected error: {error}"
    );

    // The encoder refuses the same size without base64 work.
    let mut request = Request::new("POST", "/");
    request.body = vec![0; MAX_BODY_BYTES + 1].into();
    let error = protocol::encode_request(&request).expect_err("over-cap body must be refused");
    assert!(
        matches!(error, protocol::CodecError::BodyTooLarge { .. }),
        "unexpected error: {error}"
    );

    // A body exactly at the cap is legal; the check is not off by one.
    let mut at_cap = Request::new("POST", "/");
    at_cap.body = vec![7; MAX_BODY_BYTES].into();
    let encoded = protocol::encode_request(&at_cap).expect("a body at the cap is legal");
    assert_eq!(
        protocol::decode_request(&encoded)
            .expect("a body at the cap decodes")
            .body
            .len(),
        MAX_BODY_BYTES
    );

    println!(
        "over-cap body: {} bytes declined in {} ms",
        bytes.len(),
        started.elapsed().as_millis()
    );
}

/// The C layout of `hotreload::guest::Buffer`, field for field. The size and
/// alignment are asserted by the crate's own tests; this copy lets the test
/// check the pointer contract without a public accessor.
#[repr(C)]
struct RawBuffer {
    ptr: *mut u8,
    len: usize,
    cap: usize,
    status: i32,
}
