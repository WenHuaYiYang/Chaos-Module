#include "../../supervisor/connect_log_workspace.h"

static uint32_t workspace[CHAOS_CONNECT_LOG_BYTES / sizeof(uint32_t)];

uint32_t connect_log_storage(const void *request, uint32_t command)
{
    const struct chaos_connect_log_request *layout = request;
    if (command != CHAOS_CONNECT_LOG_STORAGE || !layout ||
        layout->abi != CHAOS_CONNECT_LOG_ABI || layout->bytes != sizeof(workspace))
        return 0;
    return (uint32_t)(uintptr_t)workspace;
}

#define PLUGIN_PAGE_COUNT 0u
#define PLUGIN_FEATURE_CALLBACK connect_log_storage
#include "../native_sdk/module.inc"
