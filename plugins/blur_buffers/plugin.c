#include "../../supervisor/corona_plugin_memory.h"

static struct chaos_blur_storage buffers;

uint32_t blur_storage(const void *request, uint32_t command) {
    const struct chaos_storage_request *layout = request;
    if(command != CHAOS_READ_STORAGE || !layout || layout->layout != CHAOS_BLUR_STORAGE_V1 ||
       layout->bytes != sizeof(buffers)) return 0;
    return (uint32_t)(uintptr_t)&buffers;
}

#define PLUGIN_PAGE_COUNT 0u
#define PLUGIN_FEATURE_CALLBACK blur_storage
#include "../native_sdk/module.inc"
