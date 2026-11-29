#include <stdint.h>

static _Alignas(8) unsigned char workspace[WORKSPACE_BYTES];

static uint32_t feature_storage(const void *request, uint32_t command)
{
    const uint32_t *layout = request;
    if (command != 1u || !layout || layout[0] != WORKSPACE_ABI ||
        layout[1] != sizeof(workspace))
        return 0;
    return (uint32_t)(uintptr_t)workspace;
}

#define PLUGIN_PAGE_COUNT 0u
#define PLUGIN_FEATURE_CALLBACK feature_storage
#include "module.inc"
