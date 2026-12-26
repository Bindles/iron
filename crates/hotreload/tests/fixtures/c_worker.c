/*
 * A hand-written worker for the hotreload C ABI.
 *
 * It exists to prove the boundary is not Rust-specific: this file does not
 * include a Rust header, link a Rust crate, or share a Rust type. It parses the
 * JSON envelope, serves three small routes, and owns its response buffer.
 *
 * Routes, which `protocol_cases.json` pins:
 *
 *   GET  /       -> 200 "hello"
 *   POST /echo   -> 200 the decoded request body, byte-identical
 *   anything else -> 404 "not found"
 *
 * `HOT_RELOAD_ABI_OVERRIDE` and `HOT_RELOAD_PROTOCOL_OVERRIDE` compile a
 * deliberately incompatible worker so the loader's refusal path is tested
 * against a real library rather than a fake.
 */
#include "hotreload.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef HOT_RELOAD_ABI_OVERRIDE
#define WORKER_ABI HOT_RELOAD_ABI
#else
#define WORKER_ABI ((uint64_t)HOT_RELOAD_ABI_OVERRIDE)
#endif

#ifndef HOT_RELOAD_PROTOCOL_OVERRIDE
#define WORKER_PROTOCOL HOT_RELOAD_PROTOCOL
#else
#define WORKER_PROTOCOL ((uint32_t)HOT_RELOAD_PROTOCOL_OVERRIDE)
#endif

#define MAX_URI 2048
#define MAX_METHOD 32
/* A response this worker can produce is the request body, base64-expanded. */
#define MAX_RESPONSE (32u * 1024u * 1024u)

static const char TEXT_TYPE[] = "text/plain; charset=utf-8";
static const char OCTET_TYPE[] = "application/octet-stream";

HOT_RELOAD_EXPORT uint64_t hot_reload_abi(void) { return WORKER_ABI; }

HOT_RELOAD_EXPORT uint32_t hot_reload_protocol(void) { return WORKER_PROTOCOL; }

/*
 * Find `"name":"value"` and copy the value. This is not a JSON parser; it is a
 * bounded scanner for the four fields the envelope has. A value it cannot read
 * is reported as missing, which the caller turns into a 400 response rather
 * than a crash. Escapes are not interpreted: no route needs them, and the wire
 * encoder in the host escapes nothing this worker reads.
 */
static int field(const uint8_t *buf, size_t len, const char *name, char *out,
                 size_t cap) {
    size_t name_len = strlen(name);
    size_t index;
    for (index = 0; index + name_len + 4 < len; index++) {
        size_t start;
        size_t out_len = 0;
        if (buf[index] != '"') {
            continue;
        }
        if (memcmp(buf + index + 1, name, name_len) != 0) {
            continue;
        }
        if (buf[index + 1 + name_len] != '"' || buf[index + 2 + name_len] != ':' ||
            buf[index + 3 + name_len] != '"') {
            continue;
        }
        start = index + 4 + name_len;
        while (start + out_len < len && buf[start + out_len] != '"') {
            if (out_len + 1 >= cap) {
                return -1;
            }
            out[out_len] = (char)buf[start + out_len];
            out_len++;
        }
        if (start + out_len >= len) {
            return -1;
        }
        out[out_len] = '\0';
        return (int)out_len;
    }
    return -1;
}

static int base64_value(unsigned char character) {
    if (character >= 'A' && character <= 'Z') {
        return character - 'A';
    }
    if (character >= 'a' && character <= 'z') {
        return character - 'a' + 26;
    }
    if (character >= '0' && character <= '9') {
        return character - '0' + 52;
    }
    if (character == '+') {
        return 62;
    }
    if (character == '/') {
        return 63;
    }
    return -1;
}

/* Strict standard base64. Returns 0 on success, -1 on any malformed input. */
static int base64_decode(const char *in, size_t len, uint8_t *out, size_t cap,
                         size_t *out_len) {
    size_t index;
    size_t written = 0;
    if (len % 4 != 0) {
        return -1;
    }
    for (index = 0; index < len; index += 4) {
        int a = base64_value((unsigned char)in[index]);
        int b = base64_value((unsigned char)in[index + 1]);
        int c = in[index + 2] == '=' ? -2 : base64_value((unsigned char)in[index + 2]);
        int d = in[index + 3] == '=' ? -2 : base64_value((unsigned char)in[index + 3]);
        if (a < 0 || b < 0 || c == -1 || d == -1) {
            return -1;
        }
        if (written >= cap) {
            return -1;
        }
        out[written++] = (uint8_t)((a << 2) | (b >> 4));
        if (c == -2) {
            if (d != -2 || index + 4 != len) {
                return -1;
            }
            break;
        }
        if (written >= cap) {
            return -1;
        }
        out[written++] = (uint8_t)(((b & 15) << 4) | (c >> 2));
        if (d == -2) {
            if (index + 4 != len) {
                return -1;
            }
            break;
        }
        if (written >= cap) {
            return -1;
        }
        out[written++] = (uint8_t)(((c & 3) << 6) | d);
    }
    *out_len = written;
    return 0;
}

static const char BASE64_DIGITS[] =
    "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

static size_t base64_encode(const uint8_t *in, size_t len, char *out) {
    size_t index = 0;
    size_t written = 0;
    for (; index + 2 < len; index += 3) {
        unsigned value = ((unsigned)in[index] << 16) | ((unsigned)in[index + 1] << 8) |
                         (unsigned)in[index + 2];
        out[written++] = BASE64_DIGITS[(value >> 18) & 63];
        out[written++] = BASE64_DIGITS[(value >> 12) & 63];
        out[written++] = BASE64_DIGITS[(value >> 6) & 63];
        out[written++] = BASE64_DIGITS[value & 63];
    }
    if (index < len) {
        unsigned value = (unsigned)in[index] << 16;
        out[written++] = BASE64_DIGITS[(value >> 18) & 63];
        if (index + 1 < len) {
            value |= (unsigned)in[index + 1] << 8;
            out[written++] = BASE64_DIGITS[(value >> 12) & 63];
            out[written++] = BASE64_DIGITS[(value >> 6) & 63];
            out[written++] = '=';
        } else {
            out[written++] = BASE64_DIGITS[(value >> 12) & 63];
            out[written++] = '=';
            out[written++] = '=';
        }
    }
    out[written] = '\0';
    return written;
}

static hot_reload_buffer_t empty_buffer(int32_t status) {
    hot_reload_buffer_t buffer = {0};
    buffer.status = status;
    return buffer;
}

/* Build a valid envelope. Every allocation failure is a status, never a crash. */
static hot_reload_buffer_t respond(int status, const char *type, const uint8_t *body,
                                   size_t len) {
    size_t encoded_cap;
    size_t json_cap;
    char *encoded;
    char *json;
    int prefix;
    int written;
    hot_reload_buffer_t buffer = {0};

    if (len > MAX_RESPONSE) {
        return empty_buffer(HOT_RELOAD_STATUS_BAD_RESPONSE);
    }
    encoded_cap = (len / 3 + 1) * 4 + 1;
    encoded = (char *)malloc(encoded_cap);
    if (encoded == NULL) {
        return empty_buffer(HOT_RELOAD_STATUS_BAD_RESPONSE);
    }
    {
        size_t encoded_len = base64_encode(body, len, encoded);
        json_cap = encoded_len + 160;
        json = (char *)malloc(json_cap);
        if (json == NULL) {
            free(encoded);
            return empty_buffer(HOT_RELOAD_STATUS_BAD_RESPONSE);
        }
        prefix = snprintf(json, json_cap,
                          "{\"status\":%d,\"headers\":[[\"content-type\",\"%s\"]],"
                          "\"body\":\"",
                          status, type);
        if (prefix < 0) {
            free(encoded);
            free(json);
            return empty_buffer(HOT_RELOAD_STATUS_BAD_RESPONSE);
        }
        written = prefix;
        memcpy(json + written, encoded, encoded_len);
        written += (int)encoded_len;
        json[written++] = '"';
        json[written++] = '}';
        buffer.ptr = (uint8_t *)json;
        buffer.len = (size_t)written;
        buffer.cap = json_cap;
        buffer.status = HOT_RELOAD_STATUS_OK;
    }
    free(encoded);
    return buffer;
}

static hot_reload_buffer_t text_response(int status, const char *body) {
    return respond(status, TEXT_TYPE, (const uint8_t *)body, strlen(body));
}

HOT_RELOAD_EXPORT hot_reload_buffer_t hot_reload_dispatch(const uint8_t *request,
                                                          size_t len) {
    char method[MAX_METHOD];
    char uri[MAX_URI];
    char *encoded = NULL;
    uint8_t *raw = NULL;
    size_t raw_len = 0;
    int method_len;
    int uri_len;
    int body_len;
    hot_reload_buffer_t result;

    if (request == NULL) {
        return text_response(400, "bad request");
    }
    method_len = field(request, len, "method", method, sizeof method);
    uri_len = field(request, len, "uri", uri, sizeof uri);
    if (method_len <= 0 || uri_len <= 0) {
        return text_response(400, "bad request");
    }

    encoded = (char *)malloc(len + 1);
    raw = (uint8_t *)malloc(len + 1);
    if (encoded == NULL || raw == NULL) {
        free(encoded);
        free(raw);
        return empty_buffer(HOT_RELOAD_STATUS_BAD_RESPONSE);
    }
    body_len = field(request, len, "body", encoded, len + 1);
    if (body_len < 0 || base64_decode(encoded, (size_t)body_len, raw, len + 1, &raw_len) != 0) {
        free(encoded);
        free(raw);
        return text_response(400, "bad request");
    }

    if (strcmp(uri, "/") == 0 && strcmp(method, "GET") == 0) {
        result = text_response(200, "hello");
    } else if (strcmp(uri, "/echo") == 0 && strcmp(method, "POST") == 0) {
        result = respond(200, OCTET_TYPE, raw, raw_len);
    } else {
        result = text_response(404, "not found");
    }

    free(encoded);
    free(raw);
    return result;
}

static const char WORKER_MANIFEST[] =
    "{\"schema_version\":1,"
    "\"routes\":[{\"method\":\"GET\",\"path\":\"/\"},"
    "{\"method\":\"POST\",\"path\":\"/echo\"}],"
    "\"health\":{\"method\":\"GET\",\"path\":\"/\"},"
    "\"migrations\":[\"c_worker_base\"],"
    "\"capabilities\":{\"stream\":false,\"styles\":false,\"cancellation\":false}}";

HOT_RELOAD_EXPORT hot_reload_buffer_t hot_reload_manifest(void) {
    size_t len = sizeof(WORKER_MANIFEST) - 1;
    uint8_t *bytes = (uint8_t *)malloc(len);
    hot_reload_buffer_t buffer;
    if (bytes == NULL) {
        return empty_buffer(HOT_RELOAD_STATUS_BAD_RESPONSE);
    }
    memcpy(bytes, WORKER_MANIFEST, len);
    buffer.ptr = bytes;
    buffer.len = len;
    buffer.cap = len;
    buffer.status = HOT_RELOAD_STATUS_OK;
    return buffer;
}

HOT_RELOAD_EXPORT void hot_reload_free(hot_reload_buffer_t buffer) {
    free(buffer.ptr);
}
