#ifndef CHAOS_CORONA_PLUGIN_MEMORY_H
#define CHAOS_CORONA_PLUGIN_MEMORY_H

#include <stdint.h>
#include "corona_vendor/include/resource_hook_p67_blur.h"

#define CHAOS_CC_ATLAS_W 168u
#define CHAOS_CC_ATLAS_H 240u
#define CHAOS_BLUR_STORAGE_V1 0x424c0001u
#define CHAOS_CC_ATLAS_STORAGE_V1 0x43430001u
#define CHAOS_READ_STORAGE 1u

struct chaos_blur_storage {
    uint16_t plane[P67_BLUR_PIXELS];
    uint16_t work[P67_BLUR_PIXELS];
    uint8_t color[84*130*3];
    uint8_t button_color[84*120*3];
    uint8_t previous_raw[84*120*3];
    uint8_t published_buttons[2][84*120*3];
    uint16_t horizontal[2][336*3];
};

struct chaos_cc_atlas_storage {
    uint32_t pixels[CHAOS_CC_ATLAS_W*CHAOS_CC_ATLAS_H];
};

struct chaos_storage_request {
    uint32_t layout;
    uint32_t bytes;
};

typedef uint32_t (*chaos_storage_module)(const void *, uint32_t);

#endif
