#ifndef CHAOS_CONNECT_LOG_WORKSPACE_H
#define CHAOS_CONNECT_LOG_WORKSPACE_H

#include <stdint.h>

#define CHAOS_CONNECT_LOG_STORAGE 1u
#define CHAOS_CONNECT_LOG_ABI UINT32_C(0x434C0001)
#define CHAOS_CONNECT_LOG_BYTES 69640u

struct chaos_connect_log_request {
    uint32_t abi;
    uint32_t bytes;
};

#endif
