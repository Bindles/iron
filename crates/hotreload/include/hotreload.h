/*
 * hotreload C ABI, version 2.
 *
 * A worker is any shared library exporting these symbols. The host opens the
 * library, checks the magic and protocol, then sends a JSON request. A v1
 * worker returns one buffered JSON response. A v2 worker may also export
 * `hot_reload_dispatch_stream`, which sends a head and then bounded body
 * chunks. The only Rust-specific rule is that a buffer is allocated by the
 * worker and freed by the worker, never by the host.
 *
  * A worker may also export `hot_reload_shutdown` and `hot_reload_manifest`
 * (below). Both are optional: the shutdown hook lets a worker stop its own
 * runtime before unload, and the manifest describes routes, a read-only health
 * path, migration names and capability flags.
 *
 * Build a worker with an unwind-capable toolchain. A Rust worker must use
 * panic = "unwind"; a C worker simply must not let an exception cross
 * hot_reload_dispatch.
 *
 * The request and response JSON schema:
 *
 *   {"method":"GET","uri":"/posts","headers":[["accept","text/html"]],"body":""}
 *   {"status":200,"headers":[["content-type","text/plain"]],"body":"aGVsbG8="}
 *
 * `body` is standard base64. The host caps a body at 32 MiB.
 */
#ifndef HOT_RELOAD_H
#define HOT_RELOAD_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#ifdef _WIN32
#define HOT_RELOAD_EXPORT __declspec(dllexport)
#else
#define HOT_RELOAD_EXPORT __attribute__((visibility("default")))
#endif

/* Matches hotreload::ABI_FINGERPRINT. The low byte is the C-ABI version; the
 * rest is a stable magic, not a hash of a particular compiler. */
#define HOT_RELOAD_ABI UINT64_C(0x686f745f72656c01)

/* Matches hotreload::protocol::PROTOCOL_VERSION. A host accepts 1..=2. */
#define HOT_RELOAD_PROTOCOL 2u

#define HOT_RELOAD_STATUS_OK 0
#define HOT_RELOAD_STATUS_BAD_REQUEST 1
#define HOT_RELOAD_STATUS_PANIC 2
#define HOT_RELOAD_STATUS_BAD_RESPONSE 3
#define HOT_RELOAD_STATUS_STREAM_CLOSED 4

/*
 * Layout contract. Rust's #[repr(C)] Buffer is
 * { *mut u8, usize, usize, i32 }, in this order. The host copies `len` bytes
 * from `ptr`, then calls hot_reload_free with this exact value.
 */
typedef struct hot_reload_buffer {
    uint8_t *ptr;
    size_t len;
    size_t cap;
    int32_t status;
} hot_reload_buffer_t;

_Static_assert(offsetof(hot_reload_buffer_t, ptr) == 0,
               "hot_reload_buffer_t.ptr must be first");
_Static_assert(offsetof(hot_reload_buffer_t, len) == sizeof(uint8_t *),
               "hot_reload_buffer_t.len must follow ptr");
_Static_assert(offsetof(hot_reload_buffer_t, cap) ==
                   sizeof(uint8_t *) + sizeof(size_t),
               "hot_reload_buffer_t.cap must follow len");
_Static_assert(offsetof(hot_reload_buffer_t, status) ==
                   sizeof(uint8_t *) + 2 * sizeof(size_t),
               "hot_reload_buffer_t.status must follow cap");
_Static_assert(sizeof(hot_reload_buffer_t) == 4 * sizeof(size_t),
               "hot_reload_buffer_t must have pointer-width tail padding");
_Static_assert(_Alignof(hot_reload_buffer_t) == _Alignof(size_t),
               "hot_reload_buffer_t alignment must match size_t");

HOT_RELOAD_EXPORT uint64_t hot_reload_abi(void);
HOT_RELOAD_EXPORT uint32_t hot_reload_protocol(void);

/*
 * Decode the JSON request, produce a JSON response, and return it in a buffer
 * owned by the worker. On failure return a non-zero status and an empty buffer.
 */
HOT_RELOAD_EXPORT hot_reload_buffer_t hot_reload_dispatch(const uint8_t *request,
                                                          size_t len);

/* Release a buffer returned by hot_reload_dispatch. Called exactly once. */
HOT_RELOAD_EXPORT void hot_reload_free(hot_reload_buffer_t buffer);

/*
 * Optional protocol v2 streaming call. Return 0 when the stream completed, or
 * a status above on failure. Each frame is one tag byte followed by a payload:
 *
 *   0 + JSON response head (body must be empty)
 *   1 + one raw body chunk (at most 64 KiB)
 *
 * The first frame must be the head. `emit` returns 0 when the host accepted the
 * frame; a non-zero value means the receiver is gone and the worker must stop.
 * The callback blocks while the host's bounded channel is full, which is the
 * backpressure rule. `emit` must not unwind.
 */
typedef int32_t (*hot_reload_emit_fn)(void *context, const uint8_t *bytes, size_t len);

HOT_RELOAD_EXPORT int32_t hot_reload_dispatch_stream(
    const uint8_t *request, size_t len, hot_reload_emit_fn emit, void *context);

/*
 * Optional. Build the worker's runtime, router and caches before the first
 * request, so the request after a swap does not pay for them. Return 0 when
 * ready; a non-zero status refuses the generation and the old one keeps
 * serving. The host calls it once, after the ABI and protocol checks.
 */
HOT_RELOAD_EXPORT int32_t hot_reload_warm(void);

/*
 * Optional. Return the worker manifest as UTF-8 JSON in a hot_reload_buffer_t.
 * Schema version 1:
 *
 *   {"schema_version":1,
 *    "routes":[{"method":"GET","path":"/"}],
 *    "health":{"method":"GET","path":"/health"},
 *    "migrations":["0001_init"],
 *    "capabilities":{"stream":true,"styles":true,"cancellation":false}}
 *
 * `routes` entries carry an HTTP method and an absolute path; the host uses
 * them for route-removal warnings and browser route scoping. `health` is
 * optional; when present it must be a read-only GET or HEAD probe (GET is the
 * default), and the host uses it for pre-swap and canary promotion checks
 * instead of its configured health path while keeping the host timeout and
 * retries. `migrations` lists names in declaration order. `capabilities` is a
 * map of boolean flags; `stream`, `styles` and `cancellation` are reserved and
 * other names are kept. The host reads and validates the manifest once after
 * warm. A malformed manifest refuses the load with a named error and calls
 * `hot_reload_shutdown` when present. A worker with no manifest keeps the old
 * behavior, including the legacy `hot_reload_routes` fallback below. Release
 * the buffer with hot_reload_free.
 */
HOT_RELOAD_EXPORT hot_reload_buffer_t hot_reload_manifest(void);

/*
 * Legacy optional route listing, used only when `hot_reload_manifest` is
 * absent. Return newline-separated readable route lines in a
 * hot_reload_buffer_t. The host reads it once after warm, sorts and
 * deduplicates the lines, records a stable fingerprint, and warns when a later
 * generation adds, removes or changes routes. A non-zero status, invalid
 * UTF-8 or a listing above 64 KiB is ignored, not fatal. Release the buffer
 * with hot_reload_free.
 */
HOT_RELOAD_EXPORT hot_reload_buffer_t hot_reload_routes(void);

/*
 * Optional. Reclaim the worker's own state (a runtime, a thread pool, a
 * connection) before the host unloads the library. The host calls it after the
 * last request has returned and before the library is closed. Return a count
 * of what was released; the host ignores the value.
 *
 * A worker that owns nothing does not export it. The required symbols above
 * are enough to serve buffered requests. A v1 worker does not export
 * `hot_reload_dispatch_stream`; a v2 host falls back to the buffered call.
 */
HOT_RELOAD_EXPORT size_t hot_reload_shutdown(void);

#ifdef __cplusplus
}
#endif

#endif /* HOT_RELOAD_H */
