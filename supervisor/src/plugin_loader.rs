//! 插件装载：从 /data/chaos/plugins/<NN>/ 读清单与字节码并登记到宿主。
//!
//! 清单 `plugin.cfg` 是手机端在安装时随包投递的极简文本（每行 `key=value`），
//! 不是 .chx 里的规范化 JSON —— 手环这边只需要 id、名字、入口文件名和授权位，
//! 容器与摘要已经在手机端校验过了，不在模块里再实现一个 JSON 解析器。
//!
//! 目录编号规则与安装通道一致：**两位十进制**，`01`..`08`。装载表下标是 0 基，
//! 目录号是 1 基，转换只在 `plugin_store::slot_dir` 一处发生。
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};

use crate::fw_api;
use crate::plugin_host;

/// 待装载的槽位。write 回调只写这里，真正的读文件在 tick 里做 ——
/// 固件的同步 IO 回调里再开文件会卡死整机。
static PENDING: AtomicI32 = AtomicI32::new(-1);

/// 已扫描过的轮次。插件目录只在安装后变化，不需要每拍都扫。
static SCAN_TICKS: AtomicI32 = AtomicI32::new(0);
/// 每 40 拍（约 2 秒）扫一次插件目录，自动装载还没登记的插件。
const SCAN_PERIOD: i32 = 40;
static NATIVE_PENDING: AtomicBool = AtomicBool::new(false);
static NATIVE_PAUSED: AtomicBool = AtomicBool::new(false);

pub(crate) fn native_pending() -> bool {
    NATIVE_PENDING.load(Ordering::Acquire)
}

pub(crate) fn native_paused() -> bool {
    NATIVE_PAUSED.load(Ordering::Acquire)
}

pub(crate) fn rescan_next_tick() {
    SCAN_TICKS.store(SCAN_PERIOD, Ordering::Release);
}

/// 登记一次装载请求。重复请求以最后一次为准。
///
/// 安装通道写入新包后走这条：同时清掉"用户卸载过"的抑制位，
/// 这样重新安装的插件能被自动扫描装回来。
pub(crate) fn request(slot: usize) {
    if slot >= plugin_host::PLUGIN_MAX { return; }
    if slot < 32 {
        SUPPRESSED.fetch_and(!(1u32 << slot), Ordering::AcqRel);
    }
    PENDING.store(slot as i32, Ordering::Release);
}

/// 由 UI tick 调用：消费一次装载请求，并定期自动扫描。
///
/// 自动扫描是主路径：手环端不依赖手机再发一条命令，安装通道把文件写进
/// /data/chaos/plugins/<NN>/ 之后，下一次扫描就会把它登记上。
pub(crate) unsafe fn tick() {
    let slot = PENDING.swap(-1, Ordering::AcqRel);
    if slot >= 0 {
        let _ = load(slot as usize);
        return;
    }
    let n = SCAN_TICKS.load(Ordering::Acquire) + 1;
    if n < SCAN_PERIOD { SCAN_TICKS.store(n, Ordering::Release); return; }
    SCAN_TICKS.store(0, Ordering::Release);
    scan();
}

/// 用户主动卸载过的槽位（bit = 槽号）。
///
/// 没有这道门，卸载是**不可能生效**的：`unload` 只清装载表，目录还在，
/// 下一次自动扫描（≤2 秒）就又把它装回去 —— 手机收到"卸载成功"，插件却还在。
/// 只有安装通道往这个槽位写了新包（`request()`）才清掉这位。
static SUPPRESSED: AtomicU32 = AtomicU32::new(0);

/// 标记某槽已被用户卸载，自动扫描不再自动装回。
pub(crate) fn suppress(slot: usize) {
    if slot < plugin_host::PLUGIN_MAX {
        SUPPRESSED.fetch_or(1u32 << slot, Ordering::AcqRel);
    }
}

/// 该槽是否被用户卸载过。
pub(crate) fn is_suppressed(slot: usize) -> bool {
    slot < plugin_host::PLUGIN_MAX && SUPPRESSED.load(Ordering::Acquire) & (1u32 << slot) != 0
}

/// 每槽最近一次装载失败的原因（`LoadError` 的整数值；0 = 没失败过）。
///
/// 早先所有调用点都是 `let _ = load(slot)`，失败原因算出来就丢掉了 ——
/// 手机端拿不到任何反馈，用户只看到"装完了但没出现"，而且没有日志。
/// 这里把最后一次失败记下来，`debug_info` 页面和 IPC 查询都能读到。
static mut LOAD_ERR: [i32; plugin_host::PLUGIN_MAX] = [0; plugin_host::PLUGIN_MAX];

/// 某槽最近一次装载失败的原因；0 = 没失败过（或已成功）。
pub(crate) fn last_error(slot: usize) -> i32 {
    if slot >= plugin_host::PLUGIN_MAX { return 0; }
    unsafe { core::ptr::read_volatile(core::ptr::addr_of!(LOAD_ERR[slot])) }
}

fn record(slot: usize, err: i32) {
    if slot < plugin_host::PLUGIN_MAX {
        unsafe { core::ptr::write_volatile(core::ptr::addr_of_mut!(LOAD_ERR[slot]), err); }
    }
}

/// 扫描所有槽位，把有清单但没装载的补上。
unsafe fn scan() {
    let previous_pages = plugin_host::page_count();
    let previous_card = crate::plugin_card::card_plugin();
    let mut native_pending = false;
    let mut native_paused = false;
    for slot in 0..plugin_host::PLUGIN_MAX {
        if plugin_host::plugin(slot).is_some() { continue; }
        // 用户主动卸载过的槽位不自动装回（否则卸载在 2 秒内被自己撤销）。
        if is_suppressed(slot) { continue; }
        let mut path = [0u8; 96];
        if crate::plugin_store::slot_file(slot, b"plugin.cfg", &mut path) == 0 { continue; }
        // 只探测存在性：打开失败就跳过，不产生副作用。
        let fd = fw_api::open(path.as_ptr(), fw_api::oflag::RDONLY, 0);
        if fd < 0 { continue; }
        fw_api::close(fd);
        // 失败原因留档，不再静默丢弃。
        match load(slot) {
            Ok(()) => record(slot, 0),
            // 原生插件不归 VM 装载器管：这不是失败，别记错误码。
            // 它的存活由 plugin_native::probe 去探测。
            Err(LoadError::NativePlugin) => {
                if crate::plugin_native::disabled_on_disk(slot) {
                    native_paused = true;
                } else {
                    native_pending = true;
                }
                record(slot, 0);
            }
            Err(e) => record(slot, e as i32),
        }
    }
    let pending_changed = NATIVE_PENDING.swap(native_pending, Ordering::AcqRel) != native_pending;
    let paused_changed = NATIVE_PAUSED.swap(native_paused, Ordering::AcqRel) != native_paused;
    if pending_changed || paused_changed || previous_pages != plugin_host::page_count() {
        crate::plugin_menu::refresh_entries();
    }
    let home = crate::page::Pid::Home;
    if previous_card != crate::plugin_card::card_plugin() && crate::page_is_live(home as usize) {
        crate::render_req(home as u32);
    }
}

/// 装载失败的原因。返回给手机端，界面据此提示。
#[repr(i32)]
pub(crate) enum LoadError {
    NoArena = -3,
    NoSlot = -4,
    NoManifest = -5,
    BadManifest = -6,
    TooLarge = -7,
    BadCode = -8,
    /// 不是 VM 插件：清单里写了 `kind=native`。
    ///
    /// **这不是错误**，只是"这个目录不归我管"。用它把控制流从 VM 装载路径里
    /// 干净地分出去，避免原生插件被误判成"字节码损坏"。
    NativePlugin = -9,
}

/// 清单格式（每行 key=value，最长 256 字节）：
///   id=demo
///   name=演示
///   kind=vm | native     （缺省 vm）
///   entry=main.cxb       （仅 kind=vm 需要）
///   granted=3
///   events=0
const CFG_MAX: usize = 256;

/// 拼 `/data/chaos/plugins/<NN>/<entry>` 到 dst，返回 C 串长度（含 0），0=放不下。
///
/// 供 `plugin_host::load_code` 使用：入口文件名来自清单，长度已在上游卡过，
/// 这里再做一次上界检查，避免清单被改成超长串时写越界。
pub(crate) fn entry_path(slot: usize, entry: &[u8], dst: &mut [u8; 96]) -> usize {
    if entry.is_empty() || entry.len() > 40 { return 0; }
    crate::plugin_store::slot_file(slot, entry, dst)
}

/// 在 buf 里找 `key=` 后面的值。返回值的字节区间。
///
/// `pub(crate)` 因为 `plugin_native` 也要读同一份 `plugin.cfg`：原生插件不走
/// VM 装载路径，但它同样需要 id/name/kind/entry/granted 才能登记到宿主表里，
/// 否则设置页永远列不出它。两处必须用同一个解析口径，否则同一份清单会被
/// 读成两种结果。
pub(crate) fn value_of<'a>(buf: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let mut i = 0usize;
    while i + key.len() + 1 <= buf.len() {
        // 只认行首，避免 name= 里的子串命中 id=。
        let line_start = i == 0 || buf[i - 1] == b'\n';
        if line_start && &buf[i..i + key.len()] == key && buf[i + key.len()] == b'=' {
            let start = i + key.len() + 1;
            let mut end = start;
            while end < buf.len() && buf[end] != b'\n' && buf[end] != 0 { end += 1; }
            return Some(&buf[start..end]);
        }
        i += 1;
    }
    None
}

pub(crate) fn parse_u32(raw: &[u8]) -> u32 {
    let mut value = 0u32;
    for &c in raw {
        if !c.is_ascii_digit() { break; }
        value = value.saturating_mul(10).saturating_add((c - b'0') as u32);
    }
    value
}

/// id 只允许小写字母、数字和连字符；名字允许 UTF-8，但拒绝控制字符。
fn id_ok(raw: &[u8]) -> bool {
    if raw.is_empty() || raw.len() > 32 { return false; }
    if !raw[0].is_ascii_lowercase() { return false; }
    raw.iter().all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

fn name_ok(raw: &[u8]) -> bool {
    if raw.is_empty() || raw.len() > 48 { return false; }
    raw.iter().all(|&c| c >= 0x20 && c != 0x7f)
}

/// 入口文件名只允许小写字母、数字、下划线和点，且必须以 .cxb 结尾。
///
/// 安装通道在落盘时已经卡过一次（只允许平坦的 ASCII 叶子名），这里再卡一次
/// 是因为清单文件本身可以被别的路径改写 —— 从清单里读出来的名字同样是不可信的。
fn entry_ok(raw: &[u8]) -> bool {
    if raw.len() < 5 || raw.len() > 40 { return false; }
    if !raw.ends_with(b".cxb") { return false; }
    raw[..raw.len() - 4]
        .iter()
        .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

pub(crate) unsafe fn load(slot: usize) -> Result<(), LoadError> {
    if slot >= plugin_host::PLUGIN_MAX { return Err(LoadError::NoSlot); }

    let mut path = [0u8; 96];
    if crate::plugin_store::slot_file(slot, b"plugin.cfg", &mut path) == 0 {
        return Err(LoadError::NoManifest);
    }
    let fd = fw_api::open(path.as_ptr(), fw_api::oflag::RDONLY, 0);
    if fd < 0 { return Err(LoadError::NoManifest); }
    let mut buf = [0u8; CFG_MAX];
    let n = fw_api::read(fd, buf.as_mut_ptr(), CFG_MAX as u32);
    fw_api::close(fd);
    if n <= 0 { return Err(LoadError::BadManifest); }
    let text = &buf[..n as usize];

    let id = value_of(text, b"id").ok_or(LoadError::BadManifest)?;
    let name = value_of(text, b"name").ok_or(LoadError::BadManifest)?;
    if !id_ok(id) || !name_ok(name) { return Err(LoadError::BadManifest); }

    // ===== 插件类型：VM（字节码）还是原生（.ko）=====
    //
    // 两类插件共用 `/data/chaos/plugins/<NN>/` 和同一套槽位编号，但装载路径
    // 完全不同：VM 插件由宿主读字节码进 arena，原生插件由开机脚本 `insmod`。
    //
    // 清单里必须写明 `kind=`，否则 VM 扫描器会把原生插件目录也当成 VM 插件
    // 去读 `entry=xxx.cxb`，然后因找不到文件而报 BadCode —— 表现为
    // "原生插件装了但设置页显示字节码缺失"，很难查。
    //
    //   kind=vm    （缺省）VM 插件，需要 entry=*.cxb
    //   kind=native 原生插件，由 plugin_native 探测，VM 扫描器直接跳过
    let kind = value_of(text, b"kind").unwrap_or(b"vm");
    if kind == b"native" {
        // 原生插件不归 VM 装载器管。返回一个专门的错误，
        // 让 scan 记录"这是原生插件，不是装载失败"。
        return Err(LoadError::NativePlugin);
    }

    plugin_host::ensure_ready();
    if !plugin_host::arena_available() { return Err(LoadError::NoArena); }

    // entry 缺省时按约定用 main.cxb：早期手写的清单没这一行，别让它直接装不上。
    let entry = value_of(text, b"entry").unwrap_or(b"main.cxb");
    if !entry_ok(entry) { return Err(LoadError::BadManifest); }
    let granted = value_of(text, b"granted").map(parse_u32).unwrap_or(0);
    let events = value_of(text, b"events").map(parse_u32).unwrap_or(0);
    // 只保留宿主真能采到的事件位。清单里写了宿主不支持的位（比如充电中/
    // 蓝牙已连 —— 本仓库没有核对过的固件入口），订阅是无效的：
    // 在装载期就把它剔掉，`wants()` 自然为假，插件不会被虚假唤醒。
    // 不在这里报错，是因为这属于"能力降级"而不是"包损坏"：
    // 页面照常可用，只是那类事件不会触发。
    let events = events & crate::plugin_host::evbit::SUPPORTED;

    // 装载表下标 == 目录槽位。必须把 slot 传下去：`load_code` 和
    // `plugin_store` 都按装载表下标拼路径，让 install 自己找空位会在
    // 目录不连续时（用户删掉中间一个插件）让清单和字节码指向两个目录。
    let index = match plugin_host::install(slot, id, name, entry, granted, events) {
        Some(i) => i,
        None => {
            // 区分失败原因，别把"这个槽已经被占"也报成"内存不足" ——
            // 两者对用户的含义完全不同（前者是重复安装，后者要清插件腾地方）。
            return Err(if plugin_host::plugin(slot).is_some() {
                LoadError::NoSlot
            } else if !plugin_host::arena_available() {
                LoadError::NoArena
            } else {
                LoadError::NoSlot
            });
        }
    };
    // 字节码读进 arena。这一步失败不影响登记：页面上会显示"字节码缺失或损坏"，
    // 比"装了个插件但入口列表里没有"更容易排查。
    plugin_host::load_code(index).map_err(|_| LoadError::BadCode)
}
