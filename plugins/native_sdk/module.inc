/* SPDX-License-Identifier: AGPL-3.0-only
 *
 * Chaos native module registration, status and lifecycle transport.
 */

/* ===== ABI 定义（必须与 supervisor/src/plugin_abi.rs 逐字节一致）===== */

#define NAMED_ABI_VERSION 2u
#define ABI_VERSION      1u
#ifdef PLUGIN_ID
#define ACTIVE_ABI_VERSION NAMED_ABI_VERSION
#define UNBOUND_SLOT     0xffffffffu
#else
#define ACTIVE_ABI_VERSION ABI_VERSION
#endif
#define MAGIC_STATUS     0x31504843u   /* "CHP1" LE */
#define MAGIC_CMD        0x31434843u   /* "CHC1" LE */
#define STATUS_SIZE      192u
#define CMD_SIZE         16u

#define ST_OFFLINE       0u
#define ST_READY         1u
#define ST_FAULT         2u
#define ST_DISABLED      3u

#define CMD_PING         0u
#define CMD_BIND_PAGE    1u
#define CMD_REFRESH      2u
#define CMD_DISABLE      3u
#define CMD_REPORT       4u

/* 本插件占用的页槽位数。0 = 纯后台插件（不会出现在设置页的插件列表里）。
 * 这个样本要验证"插件自己的页面能打开"，所以声明 1 页。
 * 宿主据此决定是否授予 cap::UI_PAGE。 */
#ifndef PLUGIN_PAGE_COUNT
#define PLUGIN_PAGE_COUNT 1u
#endif
#ifndef PLUGIN_VERSION
#define PLUGIN_VERSION "1.0.0"
#endif

/* 固件指纹：由构建脚本用 -D 注入，取自 firmware.h 的 CHAOS_FIRMWARE_AP_SHA256。
 * 长度固定 32 字节（hex 解码后）。 */
#ifndef PLUGIN_FW_HASH_BYTES
#error "构建脚本必须注入 -DPLUGIN_FW_HASH_BYTES=..."
#endif

/* 槽位号：由构建脚本注入（本样本固定 0）。 */
#ifndef PLUGIN_SLOT
#define PLUGIN_SLOT 0
#endif

/* ===== 固件入口 ===== */

typedef unsigned int   u32;
typedef unsigned short u16;
typedef unsigned char  u8;
typedef unsigned int   uintptr_t;

/* 注册/反注册驱动。地址来自 firmware.h（构建时 -include）。 */
#define FW_REGISTER_DRIVER    ((uintptr_t)CHAOS_SYM_REGISTER_DRIVER)
#define FW_UNREGISTER_DRIVER  ((uintptr_t)CHAOS_SYM_UNREGISTER_DRIVER)

typedef int (*register_driver_fn)(const char *, const void *, u32, u32);
typedef int (*unregister_driver_fn)(const char *);

/* fops 布局（与 tun_module.c 同一套，已验证）：
 *   +0x00 open  +0x04 close  +0x08 read  +0x0C write
 *   +0x10 seek  +0x14 ioctl  +0x18..1C reserved
 *   +0x20 poll  +0x24..3C tail[7]
 * 总长 0x40。 */
struct fops {
    void *open, *close, *read, *write;
    void *seek, *ioctl;
    void *reserved[2];
    void *poll;
    void *tail[7];
};

_Static_assert(sizeof(void *) == 4, "ARM32 required");
_Static_assert(sizeof(struct fops) == 0x40, "fops size must be 0x40");

/* ===== 插件状态（与 supervisor 的 PluginStatus 同布局）===== */

struct plugin_status {
    u32 magic;        /*  0 */
    u32 abi;          /*  4 */
    u32 slot;         /*  8 */
    u32 state;        /* 12 */
    u32 pages;        /* 16 */
    u32 fault;        /* 20 */
    u8  version[32];  /* 24 */
    u8  fw_hash[32];  /* 56 */
    u8  reserved[104];/* 88：宿主不解释，插件可自用（本样本放诊断计数） */
};

_Static_assert(sizeof(struct plugin_status) == STATUS_SIZE,
               "plugin_status must be 192 bytes");

struct plugin_cmd {
    u32 magic, cmd, arg0, arg1;
};

_Static_assert(sizeof(struct plugin_cmd) == CMD_SIZE,
               "plugin_cmd must be 16 bytes");

/* ===== 静态状态 ===== */

static struct plugin_status g_status;
static struct fops g_fops;
/* 043 的 modlib 需要非空 .data，按已验证的 fetch 模块保留一个锚点。 */
__attribute__((used, section(".data"))) static volatile u32 g_data_anchor = 1;
/* 设备节点名必须跟 --slot 一起走。
 *
 * 宿主按 `/dev/chaos_plugin_<slot 两位>` 去探测（plugin_abi::dev_path），
 * 而这里早先写死了 "00"：装到 01 槽（目录 02）的插件会把节点建在 00 上，
 * 宿主探测 slot=1 时读 01 读不到，判定"这个槽没装插件" —— 表现为
 * "目录里有文件、手机也提示装好了，但设置页永远不显示"。
 *
 * 用 _Static_assert 保证两位数字拼接正确（slot 只允许 0..31）。 */
#ifdef PLUGIN_ID
static const char DEV_PATH[] = "/dev/chaos_plugin_id_" PLUGIN_ID;
#else
#define DEV_PATH_SLOT0 "0123456789"
static const char DEV_PATH[] = {
    '/', 'd', 'e', 'v', '/', 'c', 'h', 'a', 'o', 's', '_', 'p', 'l', 'u', 'g', 'i', 'n', '_',
    DEV_PATH_SLOT0[(PLUGIN_SLOT / 10) % 10],
    DEV_PATH_SLOT0[PLUGIN_SLOT % 10],
    '\0'
};
_Static_assert(PLUGIN_SLOT >= 0 && PLUGIN_SLOT < 32,
               "PLUGIN_SLOT must be 0..31");
#endif

/* 收到的命令计数（诊断用：宿主能通过状态块看到"命令真的到了"）。 */
static volatile u32 g_cmd_count;
static volatile u32 g_last_cmd;
static volatile u32 g_last_arg0;
static volatile u32 g_bound_pid;
static volatile u32 g_disabled;
/* register_driver 的返回值。0 = 成功。非 0 说明节点没建出来，
 * 宿主会读不到 /dev/chaos_plugin_NN —— 这是"装好了但看不到"最常见的根因，
 * 所以单独留一份给诊断读。 */
static volatile u32 g_reg_rc;

#ifdef PLUGIN_PAGE_CALLBACK
extern u32 PLUGIN_PAGE_CALLBACK(u32 content, u32 anchor);
#endif
#ifdef PLUGIN_FEATURE_CALLBACK
extern u32 PLUGIN_FEATURE_CALLBACK(const void *api, u32 command);
#endif

/* ===== 最小 libc（模块里没有 libc）===== */

static void mem_zero(void *dst, u32 n) {
    u8 *d = (u8 *)dst;
    for (u32 i = 0; i < n; ++i) d[i] = 0;
}

static void mem_copy(void *dst, const void *src, u32 n) {
    u8 *d = (u8 *)dst;
    const u8 *s = (const u8 *)src;
    for (u32 i = 0; i < n; ++i) d[i] = s[i];
}

/* ===== fops 回调 ===== */

static int pl_open(void *f) { (void)f; return 0; }
static int pl_close(void *f) { (void)f; return 0; }

/* 读：把 plugin_status 原样交给宿主。宿主按 192 字节读。 */
static int pl_read(void *f, void *buf, u32 len) {
    (void)f;
    if (!buf || len < STATUS_SIZE) return -22;
    /* 注意：`pages` 是「本插件占用的页槽位数」，宿主据此决定是否给它
       cap::UI_PAGE（有页面才在设置页列出来）。它**不是**诊断计数器 ——
       早先这里写的是 g_cmd_count，于是宿主第一次探测读到 0，认定
       "这个插件没有界面"，插件就永远不出现在设置页里。 */
    g_status.pages = PLUGIN_PAGE_COUNT;
    g_status.fault = g_disabled ? 1u : 0u;
    /* 诊断计数放 reserved 区（宿主不解释这段）：
     *   [0..4)  收到的命令总数
     *   [4..8)  最后一条命令号
     *   [8..12) 最后一条命令的 arg0（BIND_PAGE 时是页号）
     *   [12..16) register_driver 的返回值（0 = 节点建成功）
     * 想看"命令真的到了/节点建了没"就在这里读，别再占用 pages 字段。 */
    {
        u32 *diag = (u32 *)g_status.reserved;
        diag[0] = g_cmd_count;
        diag[1] = g_last_cmd;
        diag[2] = g_last_arg0;
        diag[3] = g_reg_rc;
#ifdef PLUGIN_PAGE_CALLBACK
        diag[4] = (uintptr_t)PLUGIN_PAGE_CALLBACK;
#endif
#ifdef PLUGIN_FEATURE_CALLBACK
        diag[5] = (uintptr_t)PLUGIN_FEATURE_CALLBACK;
#endif
    }
    mem_copy(buf, &g_status, STATUS_SIZE);
    return (int)STATUS_SIZE;
}

/* 写：接住宿主下发的 16 字节命令。 */
static int pl_write(void *f, const void *buf, u32 len) {
    (void)f;
    if (!buf || len < CMD_SIZE) return -22;

    struct plugin_cmd c;
    mem_copy(&c, buf, CMD_SIZE);
    if (c.magic != MAGIC_CMD) return -22;

    g_cmd_count = g_cmd_count + 1u;
    g_last_cmd = c.cmd;
    g_last_arg0 = c.arg0;

    switch (c.cmd) {
    case CMD_PING:
        break;
    case CMD_BIND_PAGE:
#ifdef PLUGIN_ID
        if (c.arg1 >= 32 || (g_status.slot != UNBOUND_SLOT && g_status.slot != c.arg1))
            return -22;
        g_status.slot = c.arg1;
#endif
        g_bound_pid = c.arg0;
        break;
    case CMD_REFRESH:
        break;
    case CMD_DISABLE:
        g_disabled = 1u;
        g_status.state = ST_DISABLED;
        break;
    case CMD_REPORT:
        break;
    default:
        return -22;
    }
    return (int)CMD_SIZE;
}

/* ===== 初始化 ===== */

/* 由构建脚本生成的 fw_hash 字节数组。 */
static const u8 k_fw_hash[32] = PLUGIN_FW_HASH_BYTES;

static void plugin_ctor(void) __attribute__((constructor));
static void plugin_ctor(void) {
    mem_zero(&g_status, sizeof(g_status));
    g_status.magic = MAGIC_STATUS;
    g_status.abi = ACTIVE_ABI_VERSION;
#ifdef PLUGIN_ID
    g_status.slot = UNBOUND_SLOT;
#else
    g_status.slot = PLUGIN_SLOT;
#endif
    g_status.state = ST_READY;
    /* 与 pl_read 里保持一致：这是"占用几个页槽位"，不是诊断计数。 */
    g_status.pages = PLUGIN_PAGE_COUNT;
    g_status.fault = 0;
    _Static_assert(sizeof(PLUGIN_VERSION) <= 32, "version string too long");
    mem_copy(g_status.version, PLUGIN_VERSION, sizeof(PLUGIN_VERSION));
    mem_copy(g_status.fw_hash, k_fw_hash, 32);

    mem_zero(&g_fops, sizeof(g_fops));
    g_fops.open = (void *)pl_open;
    g_fops.close = (void *)pl_close;
    g_fops.read = (void *)pl_read;
    g_fops.write = (void *)pl_write;

    register_driver_fn reg = (register_driver_fn)FW_REGISTER_DRIVER;
    int rc = reg(DEV_PATH, &g_fops, 0666, 0);
    g_reg_rc = (u32)rc;
    if (rc != 0) {
        /* 注册失败：把状态标成 FAULT，宿主读到就知道这个插件坏了。
         * 注意不能在这里死循环或复位 —— 一个插件失败不能影响整机。 */
        g_status.state = ST_FAULT;
        g_status.fault = 1u;
    }
}

/* 卸载钩子。手环上 rmmod 会让 app 注册链表悬空，所以正常流程不会走到这里；
 * 保留它是为了"模块被强行卸载时不留下悬空节点"。 */
static int plugin_uninit(void *arg) {
    (void)arg;
    unregister_driver_fn unreg = (unregister_driver_fn)FW_UNREGISTER_DRIVER;
    (void)unreg(DEV_PATH);
    return 0;
}

struct mod_info {
    void *uninitializer;
    void *arg;
    void *exports;
    u32 nexports;
};

int module_initialize(struct mod_info *m) {
    m->uninitializer = (void *)plugin_uninit;
    m->arg = 0;
    m->exports = 0;
    m->nexports = 0;
    return 0;
}
