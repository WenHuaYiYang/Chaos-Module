//! 插件配置存储：每个插件自己的 KV，以及高危能力的二次确认位。
//!
//! 每个插件 2 KiB KV，存在 `/data/chaos/plugins/<NN>/kv.bin`，整块覆写 +
//! 短读即清零，避免半写被当成有效配置读进来。页面和卡片共用同一份，
//! 不会出现两边状态不一致。
//!
//! 目录编号规则：**两位十进制**，与安装通道（`chaos_package.inc` 的
//! `leaf[0]='0'; leaf[1]='0'+id`）以及图标包（`icon_apply::icon_dir_of`）
//! 完全一致。此前这里写的是一位数（`'0'+index`），和安装器落盘的 `01..08`
//! 对不上，插件装完永远扫不到 —— 这条路径现在只有 `slot_dir` 一个出口。
use core::sync::atomic::{AtomicU32, AtomicU8, Ordering};

use crate::fw_api;
use crate::plugin_host::PLUGIN_MAX;

/// 每个插件 2 KiB KV，两边（页面 VM / 卡片 VM）读写同一份。
pub(crate) const KV_BYTES: usize = 2048;

/// 高危能力二次确认位的键与魔数。写在 KV 的前 4 字节。
///
/// 用一个键 + 一个魔数而不是单独文件：KV 已经是"整块覆写 + 短读清零"的
/// 持久化路径，再开一个文件就多一条可能半写的路径。
pub(crate) const KV_KEY_CONFIRM: u32 = 0;
/// "CHC1"：确认过的标记。与键分开存，避免把"键=0"误读成"已确认"。
pub(crate) const KV_CONFIRM_MAGIC: u32 = 0x4348_4331;

// KV 不占 .bss：8 x 2 KiB = 16 KiB 的零初始化数组会把模块的静态占用顶高，
// 而这部分只有真正装了插件才用得上。改成从宿主的 arena 里切 ——
// 那块是启动时一次性向固件堆申请的，本来就是给插件用的。
//
// KV 在 arena 里是**按槽号固定分区**（`plugin_host::kv_region`），不经过 bump：
// 早先 KV 和字节码抢同一个 bump 指针，装到第 3 个插件时字节码已占满，
// KV 分配返回 None 而失败是静默的 —— 读恒 0、写不生效，表现为"插件设置存不住"。
static mut KV_OFF: [usize; PLUGIN_MAX] = [usize::MAX; PLUGIN_MAX];
static LOADED: [AtomicU8; PLUGIN_MAX] = [const { AtomicU8::new(0) }; PLUGIN_MAX];

/// 目录前缀，`slot_dir` 与 `kv_path` 共用。
const DIR_ROOT: &[u8] = b"/data/chaos/plugins/";

/// 写 `/data/chaos/plugins/<NN>`（`slash` = 是否补尾斜杠）到 dst，返回写入长度。
///
/// 编号一律两位：1..=8 写成 `01`..`08`。装载表下标是 0 基，安装通道的包号
/// 是 1 基，两者靠这里 +1 对齐 —— 转换只在这一处发生。
pub(crate) fn slot_dir(slot: usize, dst: &mut [u8; 96], slash: bool) -> usize {
    let mut o = 0usize;
    dst[..DIR_ROOT.len()].copy_from_slice(DIR_ROOT);
    o += DIR_ROOT.len();
    let id = slot + 1;
    dst[o] = b'0' + ((id / 10) % 10) as u8;
    o += 1;
    dst[o] = b'0' + (id % 10) as u8;
    o += 1;
    if slash {
        dst[o] = b'/';
        o += 1;
    }
    o
}

/// 把 `/data/chaos/plugins/<NN>/<leaf>` 拼进 dst。返回 C 串长度（含结尾 0），
/// 0 表示放不下。
pub(crate) fn slot_file(slot: usize, leaf: &[u8], dst: &mut [u8; 96]) -> usize {
    let mut o = slot_dir(slot, dst, true);
    for &c in leaf {
        if o + 1 >= dst.len() { return 0; }
        dst[o] = c;
        o += 1;
    }
    if o + 1 >= dst.len() { return 0; }
    dst[o] = 0;
    o + 1
}

fn kv_path(slot: usize, dst: &mut [u8; 96]) -> usize {
    slot_file(slot, b"kv.bin", dst)
}

/// 该槽的 KV 字节区地址；0 = arena 还没就绪。
///
/// 固定分区：地址只取决于槽号，与装了几个插件、字节码用了多少无关。
unsafe fn kv_ptr(slot: usize) -> *mut u8 {
    if slot >= PLUGIN_MAX { return core::ptr::null_mut(); }
    let addr = crate::plugin_host::kv_region(slot);
    if addr == 0 { return core::ptr::null_mut(); }
    addr as *mut u8
}

/// 该槽的 KV 区是否可用。分区是预留的，arena 就绪即可用。
unsafe fn kv_ensure(slot: usize) -> bool {
    if slot >= PLUGIN_MAX { return false; }
    if KV_OFF[slot] != usize::MAX { return true; }
    let addr = crate::plugin_host::kv_region(slot);
    if addr == 0 { return false; }
    KV_OFF[slot] = (addr - crate::plugin_host::arena_base()) as usize;
    true
}

unsafe fn ensure_loaded(slot: usize) {
    if slot >= PLUGIN_MAX { return; }
    // 先确认 KV 区可用再置"已装载"位。反过来的话，一旦某次在 arena 就绪前
    // 被调到，标志位已经置上，磁盘上的 kv.bin 这一整个开机周期都不会再读。
    if !kv_ensure(slot) { return; }
    if LOADED[slot].swap(1, Ordering::AcqRel) != 0 { return; }
    let kv = kv_ptr(slot);
    if kv.is_null() { return; }
    let mut path = [0u8; 96];
    if kv_path(slot, &mut path) == 0 { return; }
    let fd = fw_api::open(path.as_ptr(), fw_api::oflag::RDONLY, 0);
    if fd < 0 {
        // 没有文件 = 全新插件，整块归零（arena 里是复用区，不能假定干净）。
        core::ptr::write_bytes(kv, 0, KV_BYTES);
        return;
    }
    let n = fw_api::read(fd, kv, KV_BYTES as u32);
    fw_api::close(fd);
    // 短读说明文件坏了或被截断，整块清零，宁可丢配置也不要读进半截数据。
    if n != KV_BYTES as i32 {
        core::ptr::write_bytes(kv, 0, KV_BYTES);
    }
}

/// 待落盘的槽位（bit = 槽号）。
///
/// **写入不能就地做**：`kv_set_u32` 的调用链是
/// `chaos_row_any`(LVGL 事件派发) → `PluginPage::on_switch` → `activate`
/// → `run_vm` → `kv_set`。在这条回调里 open/write/close 是仓库里反复验证过的
/// 崩溃轴（`plugin_loader` 的读路径早就为此改成"write 回调只登记、tick 里做"）。
/// 所以这里只改内存 + 置脏位，真正的落盘在 UI tick 的 `tick()` 里做。
static DIRTY: AtomicU32 = AtomicU32::new(0);

/// 把 KV 整块写回。先建目录再落文件：插件刚装好、目录已被安装通道建过，
/// 但用户删掉重建这条路径上目录可能不在，缺了就直接失败而不是写进根目录。
unsafe fn save(slot: usize) -> bool {
    let mut root = [0u8; 96];
    slot_dir(slot, &mut root, false);
    root[DIR_ROOT.len() + 2] = 0;
    fw_api::capture_mkdir_path(b"/data/chaos/plugins\0".as_ptr());
    fw_api::capture_mkdir_path(root.as_ptr());

    let mut path = [0u8; 96];
    if kv_path(slot, &mut path) == 0 { return false; }
    let fd = fw_api::open(path.as_ptr(), fw_api::oflag::WRONLY | fw_api::oflag::CREAT, 0o640);
    if fd < 0 { return false; }
    let kv = kv_ptr(slot);
    if kv.is_null() { fw_api::close(fd); return false; }
    let n = fw_api::write(fd, kv, KV_BYTES as u32);
    fw_api::close(fd);
    n == KV_BYTES as i32
}

/// 由 UI tick 调用：把这一拍攒下的 KV 改动落盘。
///
/// 每拍最多写一个槽：一次整块 2 KiB 覆写本身不便宜，插件连着改多个键时
/// 合并成一次写即可（位图天然去重）。剩下的留到后续的拍。
pub(crate) unsafe fn tick() {
    let bits = DIRTY.load(Ordering::Acquire);
    if bits == 0 { return; }
    let mut slot = 0usize;
    while slot < PLUGIN_MAX {
        let bit = 1u32 << slot;
        if bits & bit != 0 {
            // 先清位再写：写失败时不要把这一位永久挂住（否则每拍都重试，
            // 一直写不进去就等于把主循环拖住）。失败的语义是"这次没存上"，
            // 内存里的值仍然是对的，下一次改动会重新置位。
            DIRTY.fetch_and(!bit, Ordering::AcqRel);
            let _ = save(slot);
            return;
        }
        slot += 1;
    }
}

// ===== u32 键值读写（VM 用）=====

const KEY_SLOTS: usize = KV_BYTES / 4;

pub(crate) unsafe fn kv_get_u32(slot: usize, key: u32) -> u32 {
    if slot >= PLUGIN_MAX { return 0; }
    let i = key as usize;
    if i >= KEY_SLOTS { return 0; }
    ensure_loaded(slot);
    let kv = kv_ptr(slot);
    if kv.is_null() { return 0; }
    let kv = kv as *const u8;
    let mut b = [0u8; 4];
    for (k, out) in b.iter_mut().enumerate() {
        *out = core::ptr::read_volatile(kv.add(i * 4 + k));
    }
    u32::from_le_bytes(b)
}

pub(crate) unsafe fn kv_set_u32(slot: usize, key: u32, value: u32) {
    if slot >= PLUGIN_MAX { return; }
    let i = key as usize;
    if i >= KEY_SLOTS { return; }
    ensure_loaded(slot);
    let kv = kv_ptr(slot);
    if kv.is_null() { return; }
    let b = value.to_le_bytes();
    for (k, v) in b.iter().enumerate() {
        core::ptr::write_volatile(kv.add(i * 4 + k), *v);
    }
    // 只置脏位，落盘交给 UI tick 的 `tick()`：这条调用链可能来自 LVGL 的
    // 点击回调，在里面做 open/write/close 会踩已知的崩溃轴。
    DIRTY.fetch_or(1u32 << slot, Ordering::AcqRel);
}

/// 高危能力是否已在手环上确认过。
pub(crate) unsafe fn confirmed(slot: usize) -> bool {
    kv_get_u32(slot, KV_KEY_CONFIRM) == KV_CONFIRM_MAGIC
}

/// 记录用户在手环上确认了高危能力。回写不重试：失败就当没确认，
/// 下次进页面会重新提示，比"以为确认了其实没写进去"安全。
pub(crate) unsafe fn set_confirmed(slot: usize) -> bool {
    kv_set_u32(slot, KV_KEY_CONFIRM, KV_CONFIRM_MAGIC);
    kv_get_u32(slot, KV_KEY_CONFIRM) == KV_CONFIRM_MAGIC
}
