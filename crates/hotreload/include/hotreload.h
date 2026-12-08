/*
 * hotreload C ABI, version 1.
 *
 * A worker is any shared library exporting these four symbols. The host opens
 * the library, checks the magic and protocol, then sends a JSON request and
 * reads a JSON response. The only Rust-specific rule is that the buffer is
 * allocated by the worker and freed by the worker, never by the host.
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

/* Matches hotreload::protocol::PROTOCOL_VERSION. */
#define HOT_RELOAD_PROTOCOL 1u

#define HOT_RELOAD_STATUS_OK 0
#define HOT_RELOAD_STATUS_BAD_REQUEST 1
#define HOT_RELOAD_STATUS_PANIC 2
#define HOT_RELOAD_STATUS_BAD_RESPONSE 3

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

#ifdef __cplusplus
}
#endif

#endif /* HOT_RELOAD_H */
