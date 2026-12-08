#include "hotreload.h"

#include <stdlib.h>
#include <string.h>

static const char RESPONSE[] =
    "{\"status\":200,\"headers\":[[\"content-type\",\"text/plain\"]],"
    "\"body\":\"aGVsbG8=\"}";

HOT_RELOAD_EXPORT uint64_t hot_reload_abi(void) {
    return HOT_RELOAD_ABI;
}

HOT_RELOAD_EXPORT uint32_t hot_reload_protocol(void) {
    return HOT_RELOAD_PROTOCOL;
}

HOT_RELOAD_EXPORT hot_reload_buffer_t
hot_reload_dispatch(const uint8_t *request, size_t len) {
    (void)request;
    (void)len;

    size_t response_len = sizeof(RESPONSE) - 1;
    uint8_t *bytes = (uint8_t *)malloc(response_len);
    if (bytes == NULL) {
        hot_reload_buffer_t empty = {0};
        empty.status = HOT_RELOAD_STATUS_BAD_RESPONSE;
        return empty;
    }
    memcpy(bytes, RESPONSE, response_len);

    hot_reload_buffer_t buffer = {0};
    buffer.ptr = bytes;
    buffer.len = response_len;
    buffer.cap = response_len;
    buffer.status = HOT_RELOAD_STATUS_OK;
    return buffer;
}

HOT_RELOAD_EXPORT void hot_reload_free(hot_reload_buffer_t buffer) {
    free(buffer.ptr);
}
