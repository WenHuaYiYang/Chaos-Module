//! 插件宿主：运行期页号区、装载表、内存预算、字节码执行与页面渲染。
//!
//! 内置页 0..61 仍然走编译期静态表（registry.rs 的 PAGE_TABLE），一条路径都不动。
//! 插件页从 PLUGIN_PID_BASE 起另开一段，page_of 先查内置区间再查插件表，
//! 所以插件出问题最多是自己的页画不出来，碰不到内置页。
//!
//! 内存：模块自己的 .bss 已经吃掉 1.9 MB，插件不能无限制按需申请。这里用
//! 一次性预留的 arena：启动时向固件堆申请一整块，之后所有插件都从这块里切。
//! 系统堆只在启动时被碰一次，失败也是启动时失败，界面上能直接说内存不足，
//! 而不是运行到一半返回空指针。
//!
//! 字节码执行：VM（plugin_vm_core）只产出声明式 UI 树，控件全部由宿主建。
//! VM 永远碰不到 LVGL / 文件系统 / 蓝牙，能力通过 `VmHost` 注入。
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use crate::page::kit::section::{note_label, section_label};
use crate::page::{build_row, PageCtx, PageError, PageResult, RowSpec};
use crate::plugin_vm_core::{self as vm, Vm, VmHost};
use crate::*;

/// 插件页号紧接内置页之后（62..69）。必须和 state.rs 的 PAGE_COUNT 同源：
/// 注册链一次性交上去的页号是 PAGE_COUNT..TOTAL_PAGES，ui::page_of 也按这个区间
/// 反查适配器。此前写成 100 会导致导航到插件页时查到空槽，进页直接退回主页。
pub(crate) const PLUGIN_PID_BASE: u32 = crate::state::PAGE_COUNT as u32;
/// 最多同时装多少个原生插件。等于页槽位数。
///
/// 固件侧没有写死的页数上限（`register_app` 按 count 动态分配 pages 数组，
/// 页号是 u16），所以这个数纯粹是"预留多少"的取舍 —— 见
/// `state::PLUGIN_PAGE_SLOTS` 的说明。
pub(crate) const PLUGIN_MAX: usize = crate::state::PLUGIN_PAGE_SLOTS;

// 装载槽位数必须等于页槽位数：`ui::page_of` 用 `PLUGIN_PAGE_SLOTS` 判断"这个页号
// 是不是插件页"，再拿 `plugin_page::PAGES[slot]` 取适配器；而装载表、SLOT_MAP、
// 目录槽位都用 `PLUGIN_MAX`。两个常量各改一个就会索引越界或丢页 —— 绑死它们。
const _: () = assert!(
    PLUGIN_MAX == crate::state::PLUGIN_PAGE_SLOTS,
    "PLUGIN_MAX 与 state::PLUGIN_PAGE_SLOTS 必须相等：装载表与页槽位一一对应"
);
// 插件页号区间不能和内置页重叠。
const _: () = assert!(
    PLUGIN_PID_BASE as usize == crate::state::PAGE_COUNT,
    "插件页号基址必须紧接内置页"
);
/// 每个插件 VM 的 arena 大小（同时是字节码上限：安装通道单文件 16 KiB）。
pub(crate) const PLUGIN_ARENA_BYTES: usize = 32 * 1024;
/// 字节码区上限。
///
/// 这是**字节码**的预算，KV 另算（见 `PLUGIN_KV_BYTES`）。两者分开是必须的：
/// 早先 KV 也从这块 bump 里切，装到第 3 个插件时字节码已经占满 96 KiB，
/// `arena_alloc` 返回 None，而 KV 分配失败是**静默**的（读恒 0、写不生效），
/// 表现就是"插件设置存不住、开关点了没反应"，且只在装了 3 个插件后才出现。
///
/// 从 96 KiB 提到 512 KiB：槽位从 8 增到 32，字节码区要跟得上。注意
/// `install()` 是按 `PLUGIN_ARENA_BYTES`（32 KiB）**整块**预留的，所以
/// 512 KiB 只能同时常驻 16 个插件 —— 这是有意的：字节码实际远小于 32 KiB，
/// 整块预留是为了"装错也不越界"，宁可少装几个也不做碎片管理。
pub(crate) const PLUGIN_CODE_BYTES: usize = 512 * 1024;
/// KV 区总大小：每插件 2 KiB × 槽位数。排在字节码区之后，按槽号固定偏移。
pub(crate) const PLUGIN_KV_BYTES: usize = PLUGIN_MAX * crate::plugin_store::KV_BYTES;
/// 一次性向固件堆申请的整块大小（字节码区 + KV 区）。
pub(crate) const PLUGIN_TOTAL_BYTES: usize = PLUGIN_CODE_BYTES + PLUGIN_KV_BYTES;
/// 插件页可用的行槽数，与 state::MAX_ROWS_PER_PAGE 同源。
pub(crate) const PLUGIN_SLOTS: usize = crate::state::MAX_ROWS_PER_PAGE;

// ===== 能力位 =====
//
// 必须和手机端 `PluginPack.dart` 里 PluginCapability 的枚举顺序逐位对齐：
// 授权是用户勾选后由手机端写成整数随包传来的，两边位序错一个，
// 用户勾的和实际放开的就是两件事。
pub mod cap {
    pub const UI_PAGE: u32 = 1 << 0;
    pub const UI_CARD: u32 = 1 << 1;
    pub const CHAOS_CONFIG: u32 = 1 << 2;
    pub const EVENT_SUBSCRIBE: u32 = 1 << 3;
    // 以下六项高危能力：即使手机端勾了，手环上还要再确认一次。
    pub const FS_WRITE: u32 = 1 << 4;
    pub const SHELL_EXEC: u32 = 1 << 5;
    pub const SETTINGS_WRITE: u32 = 1 << 6;
    pub const CAPTURE: u32 = 1 << 7;
    pub const RADIO: u32 = 1 << 8;
    pub const APPS_READ: u32 = 1 << 9;
    /// 六项高危能力的合集。宿主据此判断要不要走手环侧二次确认。
    pub const DANGEROUS: u32 = FS_WRITE | SHELL_EXEC | SETTINGS_WRITE
        | CAPTURE | RADIO | APPS_READ;
}

// ===== 事件位 =====
//
// **只声明真正能采到的位。** 这里曾经有 CHARGING / BLUETOOTH 两个常量，
// 但本仓库里没有核对过的固件入口去读"充电中/蓝牙已连"，`poll_events` 从不采样，
// `event_value` 也取不到 —— 结果是插件订阅了这两个事件却永远收不到唤醒，
// 而且没有任何报错。按 fw_api 里那条纪律（宁可先不给，也不猜地址），
// 把这两个位撤掉：手机端枚举里仍保留位序，但宿主不认，等于"订阅无效"。
// 等真机核对到入口再加回来，位序不要动。
pub mod evbit {
    pub const SCREEN: u32 = 1 << 0;
    /// 保留位：暂无核对过的固件入口，宿主不采样、不唤醒。
    pub const CHARGING: u32 = 1 << 1;
    /// 保留位：同上。
    pub const BLUETOOTH: u32 = 1 << 2;
    pub const BATTERY: u32 = 1 << 3;
    pub const HEARTBEAT: u32 = 1 << 4;
    /// 宿主真正能采到、能唤醒的事件合集。清单里写了别的位也不会生效。
    pub const SUPPORTED: u32 = SCREEN | BATTERY | HEARTBEAT;
}

/// 宿主注入到 VM 的只读寄存器键（高位区间）。
///
/// 用键空间高位而不是另开 opcode：ISA v1 的 KV 读写已经过了充分测试，
/// 加一条新指令要同时改 VM、宿主和测试三处，收益不抵风险。
///
/// **只放已经过验证的固件读数**。充电中/蓝牙已连这两个状态在本仓库里
/// 没有静态核对过的入口，宁可先不给，也不猜地址 —— 猜错的代价是整机复位。
pub mod hostkey {
    /// 屏幕状态：0=熄灭 1=AOD 2=点亮
    pub const SCREEN_STATE: u32 = 0xF000_0000;
    /// 电量百分比（0..100；读不到时 0xFF）
    pub const BATTERY: u32 = 0xF000_0001;
    /// 累计心跳（每次宿主 tick 自增，插件可做时间基准）
    pub const TICKS: u32 = 0xF000_0002;
    /// 本次运行的动作号（触发重跑时非 0）
    pub const ACTION: u32 = 0xF000_0003;
    /// 上位起点：>= 本值的键都不落 KV，避免插件覆盖系统寄存器。
    pub const BASE: u32 = 0xF000_0000;
}

/// 一个已装载的插件。字符串是定长副本，不持有外部指针。
#[derive(Clone, Copy)]
pub(crate) struct Plugin {
    pub used: bool,
    pub native: bool,
    pub id: [u8; 32],
    pub id_len: usize,
    pub name: [u8; 48],
    pub name_len: usize,
    /// 入口字节码文件名（如 `main.cxb`）。
    pub entry: [u8; 40],
    pub entry_len: usize,
    /// 授权的能力位。
    pub granted: u32,
    /// 订阅的事件位。
    pub events: u32,
    /// 0 正常；非 0 表示被看门狗或越界拦下，界面标灰。
    pub fault: u8,
    /// arena 里这块插件区的起点偏移。
    pub offset: usize,
    /// arena 里字节码的实际长度（0 = 还没加载）。
    pub code_len: usize,
}

impl Plugin {
    const EMPTY: Self = Self {
        used: false,
        native: false,
        id: [0; 32],
        id_len: 0,
        name: [0; 48],
        name_len: 0,
        entry: [0; 40],
        entry_len: 0,
        granted: 0,
        events: 0,
        fault: 0,
        offset: 0,
        code_len: 0,
    };

    pub fn id_str(&self) -> &[u8] { &self.id[..self.id_len] }
    pub fn name_str(&self) -> &[u8] { &self.name[..self.name_len] }
    pub fn entry_str(&self) -> &[u8] { &self.entry[..self.entry_len] }
    pub fn healthy(&self) -> bool { self.used && self.fault == 0 }
    /// 这个插件有没有被授予某项能力。
    pub fn has(&self, bit: u32) -> bool { self.granted & bit == bit }
}

/// 装载表占用位。对外的快速判断走这里，避免每次读整表。
static OCCUPIED: [AtomicBool; PLUGIN_MAX] = [const { AtomicBool::new(false) }; PLUGIN_MAX];
static ARENA: AtomicU32 = AtomicU32::new(0);
static ARENA_TOP: AtomicUsize = AtomicUsize::new(0);
static READY: AtomicBool = AtomicBool::new(false);
static COUNT: AtomicUsize = AtomicUsize::new(0);
/// 全局心跳：每次宿主 tick 自增，插件通过 hostkey::TICKS 读。
static TICKS: AtomicU32 = AtomicU32::new(0);

/// 装载表本体。只有宿主线程读写。
static mut TABLE: [Plugin; PLUGIN_MAX] = [Plugin::EMPTY; PLUGIN_MAX];

/// 每个插件上一次渲染出的「行槽 -> 节点」映射。
///
/// 建行时 Section/Note 不占槽，所以 UI 树的下标和行槽号不是一回事：
/// is_switch_row / on_click 拿到的是行槽号，必须经这张表换成节点。
/// 这就是「is_switch_row 与建行 trailing 必须一致」那条约束的落地方式 ——
/// 两边读同一张记录，结构上不可能不一致。
#[derive(Clone, Copy)]
struct SlotInfo {
    /// 0xFF = 该槽没有节点
    kind: u8,
    /// 点击/开关时回传给 VM 的动作号
    id: u8,
}

impl SlotInfo {
    const NONE: Self = Self { kind: 0xFF, id: 0 };
}

static mut SLOT_MAP: [[SlotInfo; PLUGIN_SLOTS]; PLUGIN_MAX] =
    [[SlotInfo::NONE; PLUGIN_SLOTS]; PLUGIN_MAX];

/// 最近一次运行产出的树里，第 slot 个「占槽节点」对应的树节点下标。
///
/// 事件分发需要知道"这个槽是开关吗、动作号是多少"，两者都从这张表读，
/// 不再二次解析字节码 —— 渲染与分发读同一份快照，天然一致。
static mut SLOT_COUNT: [u8; PLUGIN_MAX] = [0; PLUGIN_MAX];

// ===== 事件寄存器（宿主 tick 采集，插件只读）=====
static EV_SCREEN_STATE: AtomicU32 = AtomicU32::new(0);
static EV_BATTERY: AtomicU32 = AtomicU32::new(0xFF);

/// 申请 arena 失败过几次。失败后不再每拍重试（那会拖慢主循环），
/// 但允许隔一段再试一次：开机早期固件堆可能被别的初始化占着，
/// 一次失败就永久放弃会让插件在整个开机周期里彻底不可用，而且没有任何反馈。
static ARENA_TRIES: AtomicU32 = AtomicU32::new(0);
/// 失败后隔多少拍再试一次。50ms 一拍时约 5 秒。
const ARENA_RETRY_TICKS: u32 = 100;

/// 一次性申请 arena。
///
/// 只能从 UI 定时器（tick）这条常规上下文调用：固件的堆在 write 回调里分配
/// 会卡死整机（实测 dd 写 /dev/chaos 后设备无响应）。所以装载入口先看
/// arena_available()，没准备好就直接报"内存不足"，绝不在这里现申请。
pub(crate) unsafe fn ensure_ready() {
    if READY.load(Ordering::Acquire) { return; }
    // 上次失败后要等够重试间隔，避免每拍都撞一次堆。
    let tries = ARENA_TRIES.load(Ordering::Acquire);
    if tries != 0 {
        let wait = ARENA_RETRY_TICKS;
        // 用"累计失败次数 × 间隔"当冷却窗，不需要额外的时间源。
        if tries < wait { ARENA_TRIES.store(tries + 1, Ordering::Release); return; }
        ARENA_TRIES.store(1, Ordering::Release);
    }
    let base = fw_api::heap_malloc(PLUGIN_TOTAL_BYTES as u32);
    if base == 0 {
        // 不置 READY：留一条以后重试的路。失败原因（NoArena）会被
        // plugin_loader 记进 LOAD_ERR，界面上能查到，不再是完全静默。
        ARENA_TRIES.store(1, Ordering::Release);
        return;
    }
    ARENA_TRIES.store(0, Ordering::Release);
    // KV 分区是预留给插件读写的，堆不保证给的是干净内存 —— 必须在交给插件前
    // 整块清零。`plugin_store::ensure_loaded` 只在"文件不存在"时才清，
    // 而它自己也要先读一次 KV 判断确认位，不清零会把上一轮的垃圾当成配置。
    core::ptr::write_bytes(
        (base as usize + PLUGIN_CODE_BYTES) as *mut u8, 0, PLUGIN_KV_BYTES);
    ARENA.store(base, Ordering::Release);
    ARENA_TOP.store(0, Ordering::Release);
    READY.store(true, Ordering::Release);
}

pub(crate) fn arena_available() -> bool { ARENA.load(Ordering::Acquire) != 0 }

/// arena 起始地址；0 = 还没申请到。
pub(crate) fn arena_base() -> u32 { ARENA.load(Ordering::Acquire) }

/// 从**字节码区**切 [bytes] 字节，返回偏移；不够返回 None。
///
/// 只服务字节码与其它按需增长的数据。KV 不走这里 —— 它在 arena 尾部有一段
/// 固定分区（见 `kv_region`），不参与 bump，装再多插件也不会被字节码挤掉。
///
/// bump 分配，不回收 —— 与模块的其他插件内存一个口径：宁可浪费一点，
/// 也不做通用 free 的碎片管理。
pub(crate) fn arena_alloc(bytes: usize) -> Option<usize> {
    if !arena_available() { return None; }
    let mut top = ARENA_TOP.load(Ordering::Acquire);
    loop {
        if top + bytes > PLUGIN_CODE_BYTES { return None; }
        match ARENA_TOP.compare_exchange_weak(
            top, top + bytes, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return Some(top),
            Err(now) => top = now,
        }
    }
}

/// 第 [slot] 个插件的 KV 区起始地址；0 = arena 还没就绪。
///
/// KV 是**按槽号固定分区**，不经过 bump 指针：这样它永远不会因为"装了几个插件"
/// 而分配失败。此前的写法让 KV 和字节码抢同一块 96 KiB，装到第 3 个插件时
/// KV 分配静默失败（读恒 0、写不生效），表现为插件设置存不住、开关点了没反应。
pub(crate) fn kv_region(slot: usize) -> u32 {
    if slot >= PLUGIN_MAX { return 0; }
    let base = ARENA.load(Ordering::Acquire);
    if base == 0 { return 0; }
    base + PLUGIN_CODE_BYTES as u32
        + (slot * crate::plugin_store::KV_BYTES) as u32
}

pub(crate) fn arena_free_bytes() -> usize {
    if !arena_available() { return 0; }
    PLUGIN_CODE_BYTES.saturating_sub(ARENA_TOP.load(Ordering::Acquire))
}

pub(crate) fn count() -> usize { COUNT.load(Ordering::Acquire) }

/// 有 `ui.page` 能力的插件数。
///
/// 设置页入口区只列这一类插件，空状态判据也要用同一个口径 ——
/// 用总装载数会让"只装了卡片型插件"的设备显示"还没有装插件"。
pub(crate) fn page_count() -> usize {
    let mut n = 0usize;
    let mut i = 0usize;
    while i < PLUGIN_MAX {
        if let Some(p) = plugin(i) {
            if p.has(cap::UI_PAGE) { n += 1; }
        }
        i += 1;
    }
    n
}

/// 找一个空位（装载表里第一个未占用下标）。
///
/// **装载路径不用它**：`install()` 的装载表下标必须等于目录槽位，用"第一个空位"
/// 会在目录不连续时让清单和字节码指向两个不同目录。这里保留给需要
/// "任意可用槽"的诊断用途。
#[allow(dead_code)]
pub(crate) fn find_slot() -> Option<usize> {
    for i in 0..PLUGIN_MAX {
        if !OCCUPIED[i].load(Ordering::Acquire) { return Some(i); }
    }
    None
}

pub(crate) fn plugin(index: usize) -> Option<&'static Plugin> {
    if index >= PLUGIN_MAX { return None; }
    if !OCCUPIED[index].load(Ordering::Acquire) { return None; }
    unsafe { Some(&TABLE[index]) }
}

/// 这块插件在 arena 里的字节码。
pub(crate) fn code(index: usize) -> Option<&'static [u8]> {
    let p = plugin(index)?;
    if p.code_len == 0 { return None; }
    let base = ARENA.load(Ordering::Acquire);
    if base == 0 { return None; }
    let ptr = (base as usize + p.offset) as *const u8;
    unsafe { Some(core::slice::from_raw_parts(ptr, p.code_len)) }
}

/// 登记一个插件。字节码由 `load_code` 另行读进 arena。
///
/// [want] 是**目录槽位**（`/data/chaos/plugins/<NN>/` 的 NN-1）。装载表下标必须
/// 与它一致：`load_code` 与 `plugin_store::slot_file` 都按装载表下标去拼路径，
/// 两者一旦错位，清单会从 A 目录读、字节码从 B 目录读。
/// `find_slot()` 返回最小空闲下标，所以目录不连续时（用户删掉中间一个插件）
/// 必然错位 —— 这里改成"槽位已被占就失败"，让错位不可能发生。
///
/// 不在这里 ensure_ready：这条路径可能来自 write 回调，堆分配会卡死整机。
pub(crate) unsafe fn install(
    want: usize, id: &[u8], name: &[u8], entry: &[u8], granted: u32, events: u32,
) -> Option<usize> {
    if !arena_available() { return None; }
    if want >= PLUGIN_MAX { return None; }
    if id.is_empty() || id.len() > 32 { return None; }
    if name.is_empty() || name.len() > 48 { return None; }
    if entry.is_empty() || entry.len() > 40 { return None; }
    // 目录槽位就是装载表下标。已被占用说明这个目录已经装过了，直接失败，
    // 不要退化成"找别的空位"—— 那会让清单和字节码指向两个不同目录。
    if OCCUPIED[want].load(Ordering::Acquire) { return None; }
    let top = ARENA_TOP.load(Ordering::Acquire);
    // 边界必须卡字节码区，不是整块 arena：KV 分区从 PLUGIN_CODE_BYTES 开始，
    // 用 PLUGIN_TOTAL_BYTES 当上界会让字节码写进 KV 区。当前常量下两者恰好
    // 相等（3 × 32 KiB == 96 KiB），所以这个错边界暂时没暴露 —— 但只要
    // PLUGIN_ARENA_BYTES 一改，就会静默踩掉 KV。
    if top + PLUGIN_ARENA_BYTES > PLUGIN_CODE_BYTES { return None; }
    let index = want;
    let mut plugin = Plugin::EMPTY;
    plugin.used = true;
    plugin.id[..id.len()].copy_from_slice(id);
    plugin.id_len = id.len();
    plugin.name[..name.len()].copy_from_slice(name);
    plugin.name_len = name.len();
    plugin.entry[..entry.len()].copy_from_slice(entry);
    plugin.entry_len = entry.len();
    plugin.granted = granted;
    plugin.events = events;
    plugin.fault = 0;
    plugin.offset = top;
    plugin.code_len = 0;
    TABLE[index] = plugin;
    SLOT_COUNT[index] = 0;
    OCCUPIED[index].store(true, Ordering::Release);
    ARENA_TOP.store(top + PLUGIN_ARENA_BYTES, Ordering::Release);
    COUNT.fetch_add(1, Ordering::AcqRel);
    Some(index)
}

/// 登记一个**原生插件**（独立 .ko）。
///
/// 与 [install] 的区别，每一条都是必要的：
///   - **不要求 arena**：原生插件的代码在内核模块里，宿主的字节码区跟它无关。
///     走 [install] 会让"arena 没申请到"这种 VM 侧的问题连带把原生插件也毙掉。
///   - **不预留 32 KiB 代码区**：那是给 VM 字节码的。原生插件白占 32 KiB
///     会让 512 KiB 的代码区只够 16 个插件，而页槽位有 32 个。
///   - `entry` 是 `.ko` 文件名，宿主不读它（只用于显示与诊断）。
///
/// 其它约束（id/name 长度、槽位唯一性、表项布局）与 [install] 完全一致，
/// 两条路径登记出来的插件在设置页、KV、能力位上没有区别。
pub(crate) unsafe fn install_native(
    want: usize, id: &[u8], name: &[u8], entry: &[u8], granted: u32, events: u32,
) -> Option<usize> {
    if want >= PLUGIN_MAX { return None; }
    if id.is_empty() || id.len() > 32 { return None; }
    if name.is_empty() || name.len() > 48 { return None; }
    if entry.is_empty() || entry.len() > 40 { return None; }
    if OCCUPIED[want].load(Ordering::Acquire) { return None; }
    let index = want;
    let mut plugin = Plugin::EMPTY;
    plugin.used = true;
    plugin.native = true;
    plugin.id[..id.len()].copy_from_slice(id);
    plugin.id_len = id.len();
    plugin.name[..name.len()].copy_from_slice(name);
    plugin.name_len = name.len();
    plugin.entry[..entry.len()].copy_from_slice(entry);
    plugin.entry_len = entry.len();
    plugin.granted = granted;
    plugin.events = events;
    plugin.fault = 0;
    // offset/code_len 保持 0：宿主不会去 arena 里读这个插件的"字节码"。
    plugin.offset = 0;
    plugin.code_len = 0;
    TABLE[index] = plugin;
    SLOT_COUNT[index] = 0;
    OCCUPIED[index].store(true, Ordering::Release);
    COUNT.fetch_add(1, Ordering::AcqRel);
    Some(index)
}

pub(crate) unsafe fn set_native_page(index: usize, has_page: bool) -> bool {
    let Some(entry) = plugin(index).filter(|entry| entry.native) else { return false; };
    let page = if has_page { cap::UI_PAGE } else { 0 };
    TABLE[index].granted = (entry.granted & !cap::UI_PAGE) | page;
    true
}

/// 把插件目录里的 `<entry>` 读进 arena，并做一次 VM 侧头部校验。
///
/// 校验用 `Vm::new` 复用同一份规则：能在装载期判死的，就不要留到渲染期
/// —— 渲染期失败只会让用户看到一页空白，装载期失败至少能标灰并给出原因。
pub(crate) unsafe fn load_code(index: usize) -> Result<(), u8> {
    let p = match plugin(index) {
        Some(p) => p,
        None => return Err(1),
    };
    let base = ARENA.load(Ordering::Acquire);
    if base == 0 { return Err(2); }

    let mut path = [0u8; 96];
    let plen = crate::plugin_loader::entry_path(index, p.entry_str(), &mut path);
    if plen == 0 { return Err(3); }

    let dst = (base as usize + p.offset) as *mut u8;
    let fd = fw_api::open(path.as_ptr(), fw_api::oflag::RDONLY, 0);
    if fd < 0 { return Err(4); }
    // 读满 arena 说明文件可能更大 —— 这种包在手机端就被 64 KiB 上限挡下了，
    // 到这里还超说明是绕过手机端直传的，按损坏处理而不是截断执行。
    let n = fw_api::read(fd, dst, PLUGIN_ARENA_BYTES as u32);
    fw_api::close(fd);
    if n <= 0 { return Err(5); }
    let len = n as usize;
    if len >= PLUGIN_ARENA_BYTES {
        TABLE[index].code_len = 0;
        return Err(7);
    }

    // 头部/版本/保留位一次判死，避免渲染期才发现是坏包。
    let bytes = core::slice::from_raw_parts(dst, len);
    if Vm::new(bytes).is_err() {
        TABLE[index].code_len = 0;
        return Err(6);
    }

    TABLE[index].code_len = len;
    TABLE[index].fault = 0;
    Ok(())
}

/// 卸载：清槽位。arena 用 bump 分配，中间被删只回收槽位不搬内存，
/// 全部卸载后整体复位 —— 宁可浪费一点，也不做通用 free 的碎片管理。
pub(crate) unsafe fn unload(index: usize) -> bool {
    if index >= PLUGIN_MAX || !OCCUPIED[index].load(Ordering::Acquire) { return false; }
    OCCUPIED[index].store(false, Ordering::Release);
    TABLE[index] = Plugin::EMPTY;
    SLOT_COUNT[index] = 0;
    let remaining = COUNT.fetch_sub(1, Ordering::AcqRel) - 1;
    if remaining == 0 { ARENA_TOP.store(0, Ordering::Release); }
    true
}

/// 把某个插件标成故障（看门狗/越界/超预算）。
pub(crate) unsafe fn fault(index: usize, code: u8) {
    if index < PLUGIN_MAX && OCCUPIED[index].load(Ordering::Acquire) {
        TABLE[index].fault = code;
        // 连续故障升级为"自动禁用"：一个每次渲染都 fault 的插件会让宿主
        // 每拍都白跑一遍 VM，用户还会看到反复闪烁的错误页。
        // 计到阈值就停掉它，其它插件不受影响（这就是崩溃隔离）。
        let n = FAULT_COUNT[index].wrapping_add(1);
        FAULT_COUNT[index] = n;
        if n >= FAULT_LIMIT {
            AUTO_DISABLED[index] = true;
            // 原生插件还要通知它自己停（VM 插件没有节点，跳过）。
            if crate::plugin_native::is_ready(index) {
                crate::plugin_native::on_crash(index);
            }
        }
    }
}

/// 每个插件累计故障次数。
static mut FAULT_COUNT: [u8; PLUGIN_MAX] = [0; PLUGIN_MAX];
/// 累计多少次故障就自动禁用。3 次足够区分"偶发"与"每次都崩"。
const FAULT_LIMIT: u8 = 3;
/// 该插件是否已被自动禁用。
static mut AUTO_DISABLED: [bool; PLUGIN_MAX] = [false; PLUGIN_MAX];

/// 该插件是否被自动禁用（崩溃隔离）。
pub(crate) fn auto_disabled(index: usize) -> bool {
    if index >= PLUGIN_MAX { return false; }
    unsafe { core::ptr::read_volatile(core::ptr::addr_of!(AUTO_DISABLED[index])) }
}

/// 用户手动重新启用（清故障计数 + 自动禁用位）。
///
/// 放在这里而不是 `unload`：自动禁用只是"停用"，装载表和 arena 都还在，
/// 用户重装/重开时不该付重新装载的代价。
pub(crate) unsafe fn clear_fault(index: usize) {
    if index >= PLUGIN_MAX { return; }
    FAULT_COUNT[index] = 0;
    AUTO_DISABLED[index] = false;
    if OCCUPIED[index].load(Ordering::Acquire) {
        TABLE[index].fault = 0;
    }
}

// ===== 事件采集 =====

/// 由 UI tick 调用：刷新宿主事件寄存器。插件通过 hostkey 只读这些值。
pub(crate) fn poll_events() {
    TICKS.fetch_add(1, Ordering::AcqRel);
    unsafe {
        EV_SCREEN_STATE.store(fw_api::screen_state(), Ordering::Release);
        EV_BATTERY.store(match fw_api::battery_percent() {
            Some(v) => v as u32,
            None => 0xFF,
        }, Ordering::Release);
    }
}

/// 某个插件是否订阅了某类事件。
///
/// 订阅要同时满足两条：清单 `events=` 里有这一位，且**拿到了
/// `event.subscribe` 能力**。早先只查 `events=`，于是没被授权订阅的插件
/// 只要在清单里写个位就能被叫醒 —— 能力位等于形同虚设。
pub(crate) fn wants(index: usize, bit: u32) -> bool {
    match plugin(index) {
        Some(p) => p.events & bit != 0 && p.granted & cap::EVENT_SUBSCRIBE != 0,
        None => false,
    }
}

/// 某个插件是否持有某项能力。
///
/// 与 `wants` 分开：`wants` 是"事件订阅"的合成判断，`has_cap` 是纯粹的
/// 授权位查询，KV 读写等地方用它。
pub(crate) fn has_cap(index: usize, bit: u32) -> bool {
    match plugin(index) {
        Some(p) => p.granted & bit != 0,
        None => false,
    }
}

/// 当前事件寄存器值。只读键一律从这里取。
pub(crate) fn event_value(key: u32) -> Option<u32> {
    let v = match key {
        hostkey::SCREEN_STATE => EV_SCREEN_STATE.load(Ordering::Acquire),
        hostkey::BATTERY => EV_BATTERY.load(Ordering::Acquire),
        hostkey::TICKS => TICKS.load(Ordering::Acquire),
        _ => return None,
    };
    Some(v)
}

// ===== VM 宿主实现 =====

/// 一次运行期间的宿主上下文。
struct RenderHost {
    index: usize,
    action: u32,
    faulted: u8,
}

impl VmHost for RenderHost {
    fn kv_get(&mut self, key: u32) -> u32 {
        // 宿主寄存器优先：高位区间是只读系统状态，插件不能覆盖也读不到 KV。
        if key >= hostkey::BASE {
            if key == hostkey::ACTION { return self.action; }
            return event_value(key).unwrap_or(0);
        }
        // 没有 chaos.config 授权的插件读不到自己的 KV。
        if !has_cap(self.index, cap::CHAOS_CONFIG) { return 0; }
        unsafe { crate::plugin_store::kv_get_u32(self.index, key) }
    }

    fn kv_set(&mut self, key: u32, value: u32) {
        // 写入必须同时有 config 授权；高位键一律忽略，不让插件改系统状态。
        if key >= hostkey::BASE { return; }
        if !has_cap(self.index, cap::CHAOS_CONFIG) { return; }
        unsafe { crate::plugin_store::kv_set_u32(self.index, key, value) }
    }

    fn now(&mut self) -> u32 { fw_api::capture_now_ms() }

    fn ui(&mut self, _node: vm::UiNode) {
        // 节点由 VM 自己写进 tree.nodes；这里不需要再存一份。
    }

    fn fault(&mut self, code: u8) { self.faulted = code; }

    // ===== 系统调用 =====
    //
    // 三个方法都把"这个插件被授予的能力位"传下去，由 plugin_syscall 查白名单
    // 决定放不放行。插件自己拿不到任何固件地址 —— 它只能报调用号/键号。

    fn sys_call(&mut self, id: u32) -> u32 {
        let granted = match plugin(self.index) {
            Some(p) => p.granted,
            None => return 0,
        };
        unsafe { crate::plugin_syscall::dispatch(id, granted) }
    }

    fn sys_set(&mut self, key: u32, value: u32) -> u32 {
        let granted = match plugin(self.index) {
            Some(p) => p.granted,
            None => return 0,
        };
        unsafe { crate::plugin_syscall::set(key, value, granted) }
    }

    fn sys_get(&mut self, key: u32) -> u32 {
        let granted = match plugin(self.index) {
            Some(p) => p.granted,
            None => return 0,
        };
        unsafe { crate::plugin_syscall::get(key, granted) }
    }
}

/// 跑一次插件，返回它产出的 UI 树。
///
/// 失败路径统一落到 `fault`：宿主标灰 + 页面显示"插件出错"，绝不 panic、
/// 也不把半个树画出去。
unsafe fn run_vm(index: usize, action: u32) -> Option<vm::UiTree> {
    let code = code(index)?;
    let mut machine = match Vm::new(code) {
        Ok(m) => m,
        Err(_) => { fault(index, 10); return None; }
    };
    // 变量 0 预置动作号：0 = 首次渲染，非 0 = 用户点了哪个动作。
    // 这一步漏了整条"按动作分支"的 ISA 约定就是死的 —— 插件写 `LOAD 0` / `JZ`
    // 永远走渲染分支，开关看着能点但状态不会变，而且不报错。
    machine.set_action(action);
    let mut host = RenderHost { index, action, faulted: 0 };
    let result = machine.run(&mut host);
    if host.faulted != 0 || result.is_err() {
        fault(index, if host.faulted != 0 { host.faulted } else { 11 });
        return None;
    }
    let tree = machine.into_tree();
    // VM 用 EVENT_SUB 声明的订阅必须落到装载表上，否则那条指令是纯装饰：
    // 插件写了 `EVENT_SUB`，事件照样不会叫醒它。
    //
    // 语义取**交集**：清单 `events=` 是用户在授权对话框里勾过的范围，
    // VM 只能在其中收窄，不能凭空扩大 —— 否则插件可以绕开安装时的授权
    // 给自己加订阅。重复取交集是稳定的（a & b & b == a & b）。
    let allowed = match plugin(index) {
        Some(p) => p.events,
        None => 0,
    };
    let effective = tree.events & allowed;
    if effective != allowed {
        unsafe { TABLE[index].events = effective; }
    }
    Some(tree)
}

/// 某个行槽上的节点信息。
fn slot_info(index: usize, slot: usize) -> SlotInfo {
    if index >= PLUGIN_MAX || slot >= PLUGIN_SLOTS { return SlotInfo::NONE; }
    unsafe { SLOT_MAP[index][slot] }
}

/// 该行槽是不是开关行（事件过滤用）。
pub(crate) fn is_switch_slot(index: usize, slot: usize) -> bool {
    slot_info(index, slot).kind == vm::ui_kind::SWITCH
}

/// 该行槽上节点的动作号；没有可点节点返回 None。
pub(crate) fn action_of_slot(index: usize, slot: usize) -> Option<u8> {
    let info = slot_info(index, slot);
    match info.kind {
        vm::ui_kind::ROW | vm::ui_kind::SWITCH | vm::ui_kind::BUTTON => Some(info.id),
        _ => None,
    }
}

/// 点击/开关某个行槽：带动作号重跑一次 VM，然后请求整页重建。
///
/// 重跑而不是"宿主直接改状态"是刻意的：插件的逻辑只存在于字节码里，
/// 宿主替它做决定就等于把语义写死在固件里，插件也就没意义了。
pub(crate) fn activate(index: usize, slot: usize) -> bool {
    let action = match action_of_slot(index, slot) {
        Some(a) => a,
        None => return false,
    };
    unsafe {
        // 高危确认行：写确认位后重建，不跑 VM —— 这一行是宿主自己的控件，
        // 不属于插件字节码，交给 VM 反而会让插件有机会篡改确认状态。
        if action == ACTION_CONFIRM {
            let _ = crate::plugin_store::set_confirmed(index);
            crate::render_req(PLUGIN_PID_BASE + index as u32);
            return true;
        }
        // 跑一次让插件把状态写进 KV；这一趟产出的 UI 树丢掉，
        // 下面统一走框架重建，避免在事件回调上下文里碰对象树。
        let _ = run_vm(index, action as u32);
        crate::render_req(PLUGIN_PID_BASE + index as u32);
    }
    true
}

const NOTE_PAUSED: &[u8] = "插件已停用\0".as_bytes();
const NOTE_NO_GRANT: &[u8] = "未授权，请先在手机上授予权限\0".as_bytes();
const NOTE_NO_ARENA: &[u8] = "内存不足，无法装载插件\0".as_bytes();
const NOTE_NO_CODE: &[u8] = "插件字节码缺失或损坏\0".as_bytes();
const NOTE_NO_PAGE: &[u8] = "这个插件没有声明页面\0".as_bytes();
/// 连续崩溃后被宿主自动停用。与"插件自报停用"分开措辞，便于用户判断是
/// "插件自己坏了"还是"宿主把它关了"。
const NOTE_CRASHED: &[u8] = "插件多次出错，已自动停用（重装或重启可恢复）\0".as_bytes();
const NOTE_NEED_CONFIRM: &[u8] = "含高危权限，需在手环上确认后才生效\0".as_bytes();
/// 高危确认行。点它就是"我在手环上确认过了"。
const ROW_CONFIRM: &[u8] = "确认授权高危能力\0".as_bytes();

/// 高危确认行的动作号。
///
/// 用一个不可能与插件自己动作号冲突的值：VM 的动作号是 u8（`UiNode.id`），
/// 所以 0xFFFF 这一档永远不会被插件产出。`activate` 见到它就写确认位，
/// 不去跑 VM。
pub(crate) const ACTION_CONFIRM: u8 = 0xFF;

/// 插件页的渲染。行来自 VM 产出的 UI 树，全部由宿主建控件 —— VM 碰不到 LVGL。
pub(crate) unsafe fn render_page(index: usize, ctx: &PageCtx, anchor: u32) -> PageResult {
    let plugin = match plugin(index) {
        Some(p) => p,
        None => return Err(PageError::RowFailed(0)),
    };
    let mut prev = anchor;

    if !arena_available() {
        let lb = note_label(ctx.content, prev, NOTE_NO_ARENA);
        if lb != 0 { prev = lb; }
    }
    // 崩溃隔离：连续 fault 到阈值的插件直接显示"已停用"，不再跑 VM。
    // 不这么做的话它每拍都会被重建一次，白烧 CPU 还让页面反复闪错误。
    if auto_disabled(index) {
        note_label(ctx.content, prev, NOTE_CRASHED);
        SLOT_COUNT[index] = 0;
        return Ok(());
    }
    if plugin.fault != 0 {
        note_label(ctx.content, prev, NOTE_PAUSED);
        SLOT_COUNT[index] = 0;
        return Ok(());
    }
    if plugin.granted == 0 {
        note_label(ctx.content, prev, NOTE_NO_GRANT);
        SLOT_COUNT[index] = 0;
        return Ok(());
    }
    // 没有 `ui.page` 能力的插件不该有自己的页面。早先只判 `granted == 0`，
    // 于是只被授予 `ui.card` 的插件照样占着一个页号、能进页 —— 能力位形同虚设。
    // 这里显示提示而不是空白，用户能看懂"这个插件没有页面"。
    if !plugin.has(cap::UI_PAGE) {
        note_label(ctx.content, prev, NOTE_NO_PAGE);
        SLOT_COUNT[index] = 0;
        return Ok(());
    }
    // 高危能力：手机端勾了还不够，手环侧必须再确认一次。确认状态记在 KV 里。
    //
    // 这里必须给出一行**可点的**确认行：只画一条说明而不提供写入入口，
    // 确认位就永远设不上，`set_confirmed` 成了死代码 —— 用户看到的是一条
    // 永远消不掉的"需确认"，而代码里注释说的"点确认"根本不存在。
    let mut confirm_slot: Option<usize> = None;
    if plugin.granted & cap::DANGEROUS != 0
        && !crate::plugin_store::confirmed(index) {
        let lb = note_label(ctx.content, prev, NOTE_NEED_CONFIRM);
        if lb != 0 { prev = lb; }
        let spec = RowSpec {
            text: ROW_CONFIRM,
            sub: core::ptr::null(),
            trailing: fw_api::trailing::FORWARD,
            clickable: true,
        };
        let r = build_row(ctx, prev, 0, &spec);
        if r != 0 {
            confirm_slot = Some(0);
            prev = r;
        }
    }

    let tree = match run_vm(index, 0) {
        Some(t) => t,
        None => {
            note_label(ctx.content, prev, NOTE_NO_CODE);
            SLOT_COUNT[index] = 0;
            return Ok(());
        }
    };

    // 先清空上一次的槽位映射，再按这次实际建出的行重填。
    for s in 0..PLUGIN_SLOTS { SLOT_MAP[index][s] = SlotInfo::NONE; }

    // 确认行占槽 0，插件自己的行从它之后开始 —— 与建行顺序一致，
    // 这样 is_switch_slot / activate 读到的槽号和屏幕上的行对得上。
    let mut slot = 0usize;
    if confirm_slot.is_some() {
        SLOT_MAP[index][0] = SlotInfo { kind: vm::ui_kind::ROW, id: ACTION_CONFIRM };
        slot = 1;
    }
    for i in 0..tree.count {
        let node = &tree.nodes[i];
        match node.kind {
            vm::ui_kind::SECTION => {
                let lb = section_label(ctx.content, prev, text_of(node));
                if lb != 0 { prev = lb; }
            }
            vm::ui_kind::NOTE => {
                let lb = note_label(ctx.content, prev, text_of(node));
                if lb != 0 { prev = lb; }
            }
            vm::ui_kind::ROW => {
                if slot >= PLUGIN_SLOTS { break; }
                let spec = RowSpec {
                    text: text_of(node),
                    sub: core::ptr::null(),
                    // 插件页的普通行**一律不带行尾控件**（没有 ">"、复选框、齿轮）。
                    //
                    // 早先这里传的是 `node.trailing`，而它的来源是个位域误解：
                    // ISA 注释写的是 `UI_ROW operand = kind<<8 | id`，实现却按
                    // `id | trailing<<8` 解析 —— 于是演示插件写的 `0x0200`
                    // （本意 kind=2）被当成 trailing=2，界面上凭空多出一个复选框。
                    // 现在 UI_ROW 的 operand 只取低 8 位当动作号，高位忽略；
                    // 行尾控件这件事由宿主决定，不给插件留"画一半"的空间。
                    trailing: fw_api::trailing::NONE,
                    clickable: true,
                };
                let r = build_row(ctx, prev, slot, &spec);
                if r == 0 { return Err(PageError::RowFailed(slot)); }
                SLOT_MAP[index][slot] = SlotInfo { kind: node.kind, id: node.id };
                prev = r;
                slot += 1;
            }
            vm::ui_kind::SWITCH => {
                if slot >= PLUGIN_SLOTS { break; }
                let spec = RowSpec {
                    text: text_of(node),
                    sub: core::ptr::null(),
                    trailing: fw_api::trailing::SWITCH,
                    clickable: true,
                };
                let r = build_row(ctx, prev, slot, &spec);
                if r == 0 { return Err(PageError::RowFailed(slot)); }
                fw_api::row_update(r, fw_api::NONE_PTR, fw_api::NONE_PTR,
                                   fw_api::NONE_PTR, 0, node.state);
                SLOT_MAP[index][slot] = SlotInfo { kind: node.kind, id: node.id };
                prev = r;
                slot += 1;
            }
            _ => {}
        }
    }
    SLOT_COUNT[index] = slot.min(255) as u8;
    Ok(())
}

/// 把 VM 的内联文本转成宿主能用的 NUL 结尾切片。
///
/// `lv_label_set_text` 要的是 C 串，而 UiNode.text 是定长数组。VM 在
/// `copy_string` 里已经把 `len` 卡在 TEXT_MAX 以内 **且要求原串带结尾 NUL**，
/// 所以 text[len] 恒为 0（数组初始化时补的），这里直接取 `[..len]` 就够：
/// 上层所有 build/注释接口只读到第一个 0 为止。
fn text_of(node: &vm::UiNode) -> &[u8] {
    let n = (node.len as usize).min(vm::TEXT_MAX);
    // 带上结尾 NUL：UI 指令建行/建标签要的是 C 串，工作区里的调用方
    // 一律按「含 0 的切片」处理（见 checklist::render）。
    &node.text[..n + 1]
}
