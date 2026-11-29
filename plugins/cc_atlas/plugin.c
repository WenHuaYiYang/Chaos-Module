#include "../../supervisor/corona_plugin_memory.h"

static struct chaos_cc_atlas_storage atlas __attribute__((aligned(64)));

uint32_t cc_atlas_storage(const void *request, uint32_t command) {
    const struct chaos_storage_request *layout = request;
    if(command != CHAOS_READ_STORAGE || !layout || layout->layout != CHAOS_CC_ATLAS_STORAGE_V1 ||
       layout->bytes != sizeof(atlas)) return 0;
    return (uint32_t)(uintptr_t)&atlas;
}

#define PLUGIN_PAGE_COUNT 0u
#define PLUGIN_FEATURE_CALLBACK cc_atlas_storage
#include "../native_sdk/module.inc"
