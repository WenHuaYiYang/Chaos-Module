/* SPDX-License-Identifier: AGPL-3.0-only */
#define PLUGIN_VERSION "demo-1.0.0"
#ifdef PLUGIN_ID
#define PLUGIN_PAGE_CALLBACK demo_page
#endif
#include "../native_sdk/module.inc"

#ifdef PLUGIN_ID
typedef u32 (*create_row_fn)(u32, const char *, const char *, u32);
typedef u32 (*align_row_fn)(u32, u32, u32, int, int);
typedef u32 (*add_event_fn)(u32, void (*)(u32), u32, u32);
typedef u32 (*event_data_fn)(u32);
typedef int (*update_row_fn)(u32, const char *, const char *, const char *, int, u8);
static u32 g_clicked;
static const char k_prompt[] = "点按测试";
static const char k_clicked[] = "点击已收到";

static void demo_click(u32 event) {
    if (g_disabled) return;
    u32 row = ((event_data_fn)CHAOS_SYM_LV_EVENT_GET_USER_DATA)(event);
    g_clicked ^= 1u;
    ((update_row_fn)CHAOS_SYM_LVX_LIST_ITEM_UPDATE)(
        row, 0, g_clicked ? k_clicked : k_prompt, 0, 0, 0);
}

u32 demo_page(u32 content, u32 anchor) {
    if (g_disabled || !content || !anchor) return 0;
    u32 row = ((create_row_fn)CHAOS_SYM_LVX_LIST_ROW_CREATE)(
        content, g_clicked ? k_clicked : k_prompt, 0, 0);
    if (row) {
        ((align_row_fn)CHAOS_SYM_LV_OBJ_ALIGN_TO)(row, anchor, 14, 0, 8);
        ((add_event_fn)CHAOS_SYM_LV_OBJ_ADD_EVENT_CB)(row, demo_click, 7, row);
    }
    return row;
}
#endif
