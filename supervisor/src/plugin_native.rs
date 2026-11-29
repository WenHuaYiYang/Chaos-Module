//! 原生插件管理：发现、握手、失败隔离、崩溃禁用。
//!
//! ## 与 VM 插件的区别
//!
//! | | VM 插件（`.chx`） | 原生插件（`.ko`） |
//! |---|---|---|
//! | 加载方式 | 宿主读字节码进 arena | 开机脚本 `insmod` |
//! | 能力 | 受 ISA + 白名单约束 | 完整固件访问 |
//! | 隔离 | 强（VM 沙箱） | 无（同内核态） |
//! | 卸载 | 立即 | **标记禁用 + 重启生效** |
//! | 页槽位 | 不占 32 个原生槽 | 占 1 个 |
//!
//! ## 失败隔离（本模块的核心职责）
//!
//! 用户明确要求：**一个插件加载失败不能影响其它**。这体现在三处：
//!
//! 1. **开机脚本**：逐个 `insmod`，每个独立判断成败，失败继续下一个
//!    （见 `installer/chaos_installer.lua` 的 `build_chaos_sh`）
//! 2. **本模块**：逐个探测 `/dev/chaos_plugin_NN`，探测不到就当它没装，
//!    不影响其它插件
//! 3. **崩溃隔离**：插件在 render 里崩了（fault 位被置），宿主标灰并禁用，
//!    其它插件照常
//!
//! ## 为什么需要"握手"而不只看 `insmod` 返回值
//!
//! `insmod` 返回 0 只代表"模块被内核接受"，不代表插件真的初始化成功 ——
//! 它可能因为固件指纹不匹配、页槽位被占、依赖缺失而在 ctor 里提前返回。
//! 所以加载后必须**读它的状态块**确认 `state == READY` 且 `abi`/`fw_hash` 匹配。
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::fw_api;
use crate::plugin_abi::{self, cmd, state as pstate, PluginCommand, PluginStatus};
use crate::plugin_host::{self, PLUGIN_MAX};

/// 每个槽位是否已成功握手（探测到 READY 的插件）。
static READY: [AtomicBool; PLUGIN_MAX] = [const { AtomicBool::new(false) }; PLUGIN_MAX];
static NAMED: [AtomicBool; PLUGIN_MAX] = [const { AtomicBool::new(false) }; PLUGIN_MAX];
static PAGE_CALLBACK: [AtomicU32; PLUGIN_MAX] = [const { AtomicU32::new(0) }; PLUGIN_MAX];
static FEATURE_CALLBACK: [AtomicU32; PLUGIN_MAX] = [const { AtomicU32::new(0) }; PLUGIN_MAX];
static PAUSED_RESIDENT: [AtomicBool; PLUGIN_MAX] = [const { AtomicBool::new(false) }; PLUGIN_MAX];
static RETIRE_PENDING: AtomicU32 = AtomicU32::new(0);
static ACTIVATION_PAUSED: AtomicBool = AtomicBool::new(false);
static LEGACY_RETIRED: AtomicU32 = AtomicU32::new(0);
static BOUND_SLOT: [AtomicU32; PLUGIN_MAX] = [const { AtomicU32::new(0) }; PLUGIN_MAX];
/// 每个槽位最近一次探测到的状态（`pstate::*`）。
static LAST_STATE: [AtomicU32; PLUGIN_MAX] = [const { AtomicU32::new(pstate::OFFLINE) }; PLUGIN_MAX];
/// 每个槽位最近一次探测到的故障码（0 = 正常）。
static LAST_FAULT: [AtomicU32; PLUGIN_MAX] = [const { AtomicU32::new(0) }; PLUGIN_MAX];
/// 每个槽位自报的页槽位数（状态块 +16）。0 = 这个插件没有界面。
///
/// 用于决定是否给 `cap::UI_PAGE`：插件认领了页槽位才在设置页列出来，
/// 否则会列出"点进去空白"的入口。
static LAST_PAGES: [AtomicU32; PLUGIN_MAX] = [const { AtomicU32::new(0) }; PLUGIN_MAX];
/// 每个槽位自报的 `register_driver` 返回值（状态块 reserved[12..16]）。
///
/// 0 = 设备节点建成功。非 0 说明插件 `insmod` 了但 `/dev/chaos_plugin_NN`
/// 没建出来，宿主读状态块会永远失败 —— 这正是"插件装了、目录也在，但设置页
/// 说没装"最常见的原因。把它暴露出来，用户/日志能直接看到真正的错误码，
/// 而不是笼统的"没就绪"。
static LAST_REG_RC: [AtomicU32; PLUGIN_MAX] = [const { AtomicU32::new(0) }; PLUGIN_MAX];
/// 每个槽位是否被自动禁用（崩溃后置位，重启才清）。
static AUTO_DISABLED: [AtomicBool; PLUGIN_MAX] = [const { AtomicBool::new(false) }; PLUGIN_MAX];
/// 每个槽位是否被用户主动禁用（重启才清）。
static USER_DISABLED: [AtomicBool; PLUGIN_MAX] = [const { AtomicBool::new(false) }; PLUGIN_MAX];
/// 探测轮次。探测有 IO 开销，不需要每拍都做。
static SCAN_TICKS: AtomicU32 = AtomicU32::new(0);
/// 每 40 拍（约 2 秒）探测一轮。
const SCAN_PERIOD: u32 = 40;

/// 该槽位是否有已就绪的原生插件。
pub(crate) fn is_ready(slot: usize) -> bool {
    slot < PLUGIN_MAX && READY[slot].load(Ordering::Acquire)
}

/// 该槽位是否被自动禁用（崩溃后）。
pub(crate) fn is_auto_disabled(slot: usize) -> bool {
    slot < PLUGIN_MAX && AUTO_DISABLED[slot].load(Ordering::Acquire)
}

/// 该槽位最近一次探测到的状态。
pub(crate) fn last_state(slot: usize) -> u32 {
    if slot >= PLUGIN_MAX { return pstate::OFFLINE; }
    LAST_STATE[slot].load(Ordering::Acquire)
}

/// 该槽位最近一次探测到的故障码。
pub(crate) fn last_fault(slot: usize) -> u32 {
    if slot >= PLUGIN_MAX { return 0; }
    LAST_FAULT[slot].load(Ordering::Acquire)
}

/// 该槽位插件自报的 `register_driver` 返回值（0 = 设备节点建成功）。
///
/// 非 0 时宿主根本读不到 `/dev/chaos_plugin_NN`，插件永远"未就绪"。
/// 这是排查"装了但设置页不显示"最直接的线索。
pub(crate) fn last_reg_rc(slot: usize) -> u32 {
    if slot >= PLUGIN_MAX { return 0; }
    LAST_REG_RC[slot].load(Ordering::Acquire)
}

/// 已就绪的原生插件数。
pub(crate) fn ready_count() -> usize {
    let mut n = 0usize;
    let mut i = 0usize;
    while i < PLUGIN_MAX {
        if READY[i].load(Ordering::Acquire) { n += 1; }
        i += 1;
    }
    n
}

/// 有多少个原生插件处于"已禁用但需要重启才真正卸载"的状态。
///
/// 手环上 `rmmod` 会让 app 注册链表的条目悬空（切表盘时崩），所以原生插件
/// 的卸载只能是"标记禁用 + 重启生效"。手机端读这个数决定要不要提示用户
/// "重启后生效" —— 不提示就是骗人。
pub(crate) fn pending_reboot_count() -> usize {
    let mut n = 0usize;
    let mut i = 0usize;
    while i < PLUGIN_MAX {
        // 被禁用过（用户禁用或自动禁用）但模块还在的，都算待重启。
        if AUTO_DISABLED[i].load(Ordering::Acquire) || USER_DISABLED[i].load(Ordering::Acquire)
            || PAUSED_RESIDENT[i].load(Ordering::Acquire)
        {
            n += 1;
        }
        i += 1;
    }
    n
}

/// 把一个已就绪的原生插件登记到宿主表里。
///
/// **这一步是必须的，不是可选的**：设置页/插件列表页列的是
/// `plugin_host::plugin(i)`，只有登记过才存在。早先 `probe()` 只置 `READY[slot]`
/// 就返回了，于是原生插件"装上了、握手也过了"，但设置页永远看不到它 ——
/// 手机端还会因为重装同名包收到 `0x62 EXIST`（包确实在），非常误导。
///
/// 清单（`plugin.cfg`）在安装时随包投递，由 `plugin_loader::value_of` 用与 VM
/// 插件完全相同的口径解析，避免同一份文件被读成两种结果。
///
/// 已登记的插件可以在收到 BIND_PAGE 后补报页面。
unsafe fn register(slot: usize, text: &[u8]) -> bool {
    let pages = LAST_PAGES[slot].load(Ordering::Acquire);
    let Some(id) = crate::plugin_loader::value_of(text, b"id") else { return false; };
    if let Some(p) = plugin_host::plugin(slot) {
        if !p.native { return false; }
        if p.id_str() == id { return plugin_host::set_native_page(slot, pages > 0); }
        mark_unavailable(slot);
    }
    let Some(name) = crate::plugin_loader::value_of(text, b"name") else { return false; };
    let entry = crate::plugin_loader::value_of(text, b"entry").unwrap_or(b"plugin.ko");
    let granted = crate::plugin_loader::value_of(text, b"granted")
        .map(crate::plugin_loader::parse_u32)
        .unwrap_or(0);
    let events = crate::plugin_loader::value_of(text, b"events")
        .map(crate::plugin_loader::parse_u32)
        .unwrap_or(0);
    let mut caps = granted;
    if pages > 0 { caps |= plugin_host::cap::UI_PAGE; } else { caps &= !plugin_host::cap::UI_PAGE; }
    plugin_host::install_native(slot, id, name, entry, caps, events & plugin_host::evbit::SUPPORTED).is_some()
}

pub(crate) unsafe fn native_manifest(slot: usize, text: &mut [u8; 512]) -> Option<&[u8]> {
    let mut path = [0u8; 96];
    if crate::plugin_store::slot_file(slot, b"plugin.cfg", &mut path) == 0 { return None; }
    let fd = fw_api::open(path.as_ptr(), fw_api::oflag::RDONLY, 0);
    if fd < 0 { return None; }
    let n = fw_api::read(fd, text.as_mut_ptr(), text.len() as u32);
    fw_api::close(fd);
    if n <= 0 || n as usize > text.len() { return None; }
    let text = &text[..n as usize];
    (crate::plugin_loader::value_of(text, b"kind") == Some(b"native")).then_some(text)
}

pub(crate) unsafe fn disabled_on_disk(slot: usize) -> bool {
    let mut path = [0u8; 96];
    if crate::plugin_store::slot_file(slot, b"disabled", &mut path) == 0 { return false; }
    let fd = fw_api::open(path.as_ptr(), fw_api::oflag::RDONLY, 0);
    if fd < 0 { return false; }
    let mut byte = 0;
    let count = fw_api::read(fd, &mut byte, 1);
    fw_api::close(fd);
    count == 1
}

/// 读一个槽位的状态块。返回 None = 节点打不开（该槽没有插件）。
///
/// 这是**唯一的**插件存活判据：`insmod` 成功不代表插件可用，
/// 必须能读到合法的状态块才算。
pub(crate) unsafe fn read_status(path: &[u8]) -> Option<PluginStatus> {
    let fd = fw_api::open(path.as_ptr(), fw_api::oflag::RDONLY, 0);
    if fd < 0 { return None; }
    let mut raw = [0u8; PluginStatus::SIZE];
    let n = fw_api::read(fd, raw.as_mut_ptr(), PluginStatus::SIZE as u32);
    fw_api::close(fd);
    if n != PluginStatus::SIZE as i32 { return None; }

    // 按字节解，不用 transmute：结构体里有 u32 数组，直接 transmute 依赖对齐，
    // 而 `raw` 是 [u8; 192]，对齐只保证 1。手工拼更安全也更好审。
    let magic = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
    if magic != plugin_abi::MAGIC_STATUS { return None; }
    let abi = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
    let slot_r = u32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]);
    let state = u32::from_le_bytes([raw[12], raw[13], raw[14], raw[15]]);
    let pages = u32::from_le_bytes([raw[16], raw[17], raw[18], raw[19]]);
    let fault = u32::from_le_bytes([raw[20], raw[21], raw[22], raw[23]]);
    let mut version = [0u8; 32];
    version.copy_from_slice(&raw[24..56]);
    let mut fw_hash = [0u8; plugin_abi::FW_HASH_LEN];
    fw_hash.copy_from_slice(&raw[56..88]);
    let mut reserved = [0u8; 104];
    reserved.copy_from_slice(&raw[88..192]);

    let mut st = PluginStatus::empty();
    st.magic = magic;
    st.abi = abi;
    st.slot = slot_r;
    st.state = state;
    st.pages = pages;
    st.fault = fault;
    st.version = version;
    st.fw_hash = fw_hash;
    st.reserved = reserved;
    Some(st)
}

pub(crate) fn version(st: &PluginStatus) -> &[u8] {
    let end = st.version.iter().position(|&c| c == 0).unwrap_or(st.version.len());
    &st.version[..end]
}

pub(crate) fn matches_named_device(st: &PluginStatus) -> bool {
    st.abi == plugin_abi::NAMED_ABI_VERSION && st.fw_hash == fw_hash()
}

/// 给一个槽位的插件下发命令。返回是否写入成功。
unsafe fn send(slot: usize, c: PluginCommand) -> bool {
    let mut path = [0u8; plugin_abi::MAX_DEV_PATH];
    let valid = if NAMED[slot].load(Ordering::Acquire) {
        plugin_host::plugin(slot).is_some_and(|p| plugin_abi::named_dev_path(p.id_str(), &mut path))
    } else {
        plugin_abi::dev_path(slot, &mut path) != 0
    };
    if !valid { return false; }
    let fd = fw_api::open(path.as_ptr(), fw_api::oflag::WRONLY, 0);
    if fd < 0 { return false; }
    let raw = [
        c.magic.to_le_bytes(), c.cmd.to_le_bytes(),
        c.arg0.to_le_bytes(), c.arg1.to_le_bytes(),
    ];
    let mut buf = [0u8; PluginCommand::SIZE];
    buf[0..4].copy_from_slice(&raw[0]);
    buf[4..8].copy_from_slice(&raw[1]);
    buf[8..12].copy_from_slice(&raw[2]);
    buf[12..16].copy_from_slice(&raw[3]);
    let n = fw_api::write(fd, buf.as_ptr(), PluginCommand::SIZE as u32);
    fw_api::close(fd);
    n == PluginCommand::SIZE as i32
}

/// 探测一个槽位并更新状态。返回该槽是否可用。
unsafe fn probe(slot: usize) -> bool {
    let mut manifest_buf = [0u8; 512];
    let manifest = native_manifest(slot, &mut manifest_buf);
    if manifest.is_some() && disabled_on_disk(slot) {
        if is_ready(slot) { PAUSED_RESIDENT[slot].store(true, Ordering::Release); }
        LAST_STATE[slot].store(pstate::DISABLED, Ordering::Release);
        LAST_FAULT[slot].store(0, Ordering::Release);
        LAST_PAGES[slot].store(0, Ordering::Release);
        LAST_REG_RC[slot].store(0, Ordering::Release);
        mark_unavailable(slot);
        return false;
    }
    let status = manifest.and_then(|text| {
        let id = crate::plugin_loader::value_of(text, b"id")?;
        let official = crate::plugin_live::is_official(id);
        let mut path = [0u8; plugin_abi::MAX_DEV_PATH];
        if plugin_abi::named_dev_path(id, &mut path) {
            if let Some(st) = read_status(&path) {
                if (0..PLUGIN_MAX).any(|other| {
                    other != slot && NAMED[other].load(Ordering::Acquire)
                        && plugin_host::plugin(other).is_some_and(|p| p.id_str() == id)
                }) {
                    return None;
                }
                if official && crate::plugin_loader::value_of(text, b"version")
                    .is_some_and(|expected| expected != version(&st))
                {
                    return None;
                }
                return Some((st, true, official, text));
            }
        }
        if LEGACY_RETIRED.load(Ordering::Acquire) & (1 << slot) != 0 { return None; }
        plugin_abi::dev_path(slot, &mut path);
        read_status(&path).map(|st| (st, false, false, text))
    });
    let Some((st, named, rebindable, text)) = status else {
        LAST_STATE[slot].store(pstate::OFFLINE, Ordering::Release);
        LAST_FAULT[slot].store(0, Ordering::Release);
        LAST_PAGES[slot].store(0, Ordering::Release);
        LAST_REG_RC[slot].store(0, Ordering::Release);
        mark_unavailable(slot);
        return false;
    };

    LAST_STATE[slot].store(st.state, Ordering::Release);
    LAST_FAULT[slot].store(st.fault, Ordering::Release);
    // 插件把 register_driver 的返回值放在 reserved[12..16]（见 demo_native）。
    // 读不到就保持 0（老插件不写这段，不能用它判断"没建节点"）。
    LAST_REG_RC[slot].store(
        u32::from_le_bytes([
            st.reserved[12], st.reserved[13], st.reserved[14], st.reserved[15],
        ]),
        Ordering::Release,
    );

    // ABI 与固件指纹必须匹配 —— 不匹配就禁用，而不是"试着跑一下"。
    // 布局不同会让插件读到错误的偏移，表现为乱码或直接复位。
    let expected_abi = if named { plugin_abi::NAMED_ABI_VERSION } else { plugin_abi::ABI_VERSION };
    let valid_slot = st.slot as usize == slot || (named && st.slot == plugin_abi::UNBOUND_SLOT)
        || (rebindable && st.slot < PLUGIN_MAX as u32);
    if st.abi != expected_abi || st.fw_hash != fw_hash() || !valid_slot
    {
        mark_unavailable(slot);
        return false;
    }
    // 插件自报故障：标灰，但保留节点（用户能看到"插件出错"）。
    if st.state == pstate::FAULT || st.fault != 0 {
        mark_unavailable(slot);
        return false;
    }
    if st.state != pstate::READY {
        mark_unavailable(slot);
        return false;
    }

    let callback = |at| {
        if !named { return 0; }
        let addr = u32::from_le_bytes([st.reserved[at], st.reserved[at+1], st.reserved[at+2], st.reserved[at+3]]);
        if addr & 1 == 0 { 0 } else { addr }
    };
    let page = callback(plugin_abi::PAGE_CALLBACK_OFFSET);
    let feature = callback(plugin_abi::FEATURE_CALLBACK_OFFSET);
    let pages = if named && page == 0 { 0 } else { st.pages };
    LAST_PAGES[slot].store(pages, Ordering::Release);
    if !register(slot, text) {
        mark_unavailable(slot);
        return false;
    }
    NAMED[slot].store(named, Ordering::Release);
    let bound_slot = if named && st.slot != plugin_abi::UNBOUND_SLOT { st.slot } else { slot as u32 };
    BOUND_SLOT[slot].store(bound_slot, Ordering::Release);
    PAGE_CALLBACK[slot].store(page, Ordering::Release);
    if feature != 0 && feature != FEATURE_CALLBACK[slot].load(Ordering::Acquire) {
        let callback: plugin_abi::FeatureCallback = core::mem::transmute(feature as usize);
        if let Some(plugin) = plugin_host::plugin(slot) {
            match plugin.id_str() {
                crate::s541_launcher::PLUGIN_ID => crate::s541_launcher::attach(callback),
                crate::floating_ball::PLUGIN_ID => crate::floating_ball::attach(callback),
                _ => {}
            }
        }
    }
    FEATURE_CALLBACK[slot].store(feature, Ordering::Release);
    PAUSED_RESIDENT[slot].store(false, Ordering::Release);
    if named {
        if let Some(plugin) = plugin_host::plugin(slot) {
            crate::plugin_live::set_mounted(plugin.id_str(), true);
        }
    }
    READY[slot].store(true, Ordering::Release);
    true
}

unsafe fn mark_unavailable(slot: usize) {
    READY[slot].store(false, Ordering::Release);
    PAGE_CALLBACK[slot].store(0, Ordering::Release);
    let feature = FEATURE_CALLBACK[slot].swap(0, Ordering::AcqRel);
    let named = NAMED[slot].swap(false, Ordering::AcqRel);
    // VM 插件共享宿主表，每个 VM 槽都没有原生设备节点。
    if let Some(plugin) = plugin_host::plugin(slot).filter(|entry| entry.native) {
        let had_page = plugin.has(plugin_host::cap::UI_PAGE);
        if feature != 0 {
            match plugin.id_str() {
                crate::s541_launcher::PLUGIN_ID => crate::s541_launcher::request_stop(feature),
                crate::floating_ball::PLUGIN_ID => crate::floating_ball::request_stop(feature),
                _ => {}
            }
        }
        if named { crate::plugin_live::set_mounted(plugin.id_str(), false); }
        plugin_host::unload(slot);
        if had_page { crate::plugin_menu::refresh_entries(); }
    }
}

/// 禁用某个槽位的插件（下发 DISABLE 命令 + 本地置位）。
///
/// 注意：**这只是让插件停止工作，模块本身还留在内核里**。
/// 手环上 `rmmod` 会让 app 注册链表的条目悬空（切表盘时崩），
/// 所以真正的卸载必须重启。这条限制是固件决定的，绕不过去。
unsafe fn disable(slot: usize, reason: u32) {
    let _ = send(slot, PluginCommand::new(cmd::DISABLE, reason, 0));
    mark_unavailable(slot);
    if reason != 0 {
        AUTO_DISABLED[slot].store(true, Ordering::Release);
    }
}

/// 崩溃隔离：某个插件在 render 里出错时调用。
///
/// 置自动禁用位并下发 DISABLE，其它插件不受影响。下次开机自动禁用位会清空，
/// 用户可以再试一次（固件更新可能已修复问题）。
pub(crate) unsafe fn on_crash(slot: usize) {
    if slot >= PLUGIN_MAX { return; }
    disable(slot, 1);
}

/// 用户主动禁用（配置里关掉）。不置 `AUTO_DISABLED` —— 这是用户意愿。
pub(crate) unsafe fn disable_by_user(slot: usize) {
    if slot >= PLUGIN_MAX { return; }
    USER_DISABLED[slot].store(true, Ordering::Release);
    disable(slot, 0);
}

#[no_mangle]
pub unsafe extern "C" fn chaos_native_plugin_retired(directory: u32) {
    if (1..=PLUGIN_MAX as u32).contains(&directory) {
        let slot = directory as usize - 1;
        let mut path = [0u8; plugin_abi::MAX_DEV_PATH];
        if plugin_abi::dev_path(slot, &mut path) != 0 &&
            read_status(&path).is_some_and(|st| st.abi == plugin_abi::ABI_VERSION && st.fw_hash == fw_hash())
        {
            LEGACY_RETIRED.fetch_or(1 << slot, Ordering::Release);
        }
        RETIRE_PENDING.fetch_or(1 << slot, Ordering::Release);
    }
}

pub(crate) fn needs_restart(slot: usize) -> bool {
    AUTO_DISABLED[slot].load(Ordering::Acquire)
        || USER_DISABLED[slot].load(Ordering::Acquire)
}

pub(crate) fn retiring(slot: usize) -> bool {
    RETIRE_PENDING.load(Ordering::Acquire) & (1 << slot) != 0
}

pub(crate) fn retirement_pending() -> bool {
    RETIRE_PENDING.load(Ordering::Acquire) != 0 || ACTIVATION_PAUSED.load(Ordering::Acquire)
}

/// 宿主固件指纹（与 `firmware.h` 的 `CHAOS_FIRMWARE_AP_SHA256` 同源）。
fn fw_hash() -> [u8; plugin_abi::FW_HASH_LEN] {
    // `firmware_target` 里的常量是字符串形式，这里按字节转一次。
    // 编译期就固定，不需要运行时解析。
    let mut out = [0u8; plugin_abi::FW_HASH_LEN];
    let hex = crate::firmware_target::AP_SHA256.as_bytes();
    let mut i = 0usize;
    while i < plugin_abi::FW_HASH_LEN && i * 2 + 1 < hex.len() {
        out[i] = (hex_val(hex[i * 2]) << 4) | hex_val(hex[i * 2 + 1]);
        i += 1;
    }
    out
}

fn hex_val(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        b'A'..=b'F' => c - b'A' + 10,
        _ => 0,
    }
}

/// 由 UI tick 调用：定期探测所有槽位。
///
/// 放 tick 里而不是开机一次做完，是因为：
/// - 开机早期固件堆/设备节点可能还没就绪，探不到会被误判成"没装"
/// - 插件可能在运行期被用户重启（状态从 OFFLINE 变 READY）
#[export_name = "chaos_native_ui_tick"]
pub(crate) unsafe extern "C" fn tick() {
    // Leave the retirement bit set until the UI has removed the old callbacks.
    let mut retire_mask = RETIRE_PENDING.load(Ordering::Acquire);
    let had_retirements = retire_mask != 0;
    ACTIVATION_PAUSED.store(had_retirements, Ordering::Release);
    while retire_mask != 0 {
        let slot = retire_mask.trailing_zeros() as usize;
        let bit = 1 << slot;
        retire_mask &= !bit;
        if is_ready(slot) {
            PAUSED_RESIDENT[slot].store(true, Ordering::Release);
            mark_unavailable(slot);
        }
        AUTO_DISABLED[slot].store(false, Ordering::Release);
        USER_DISABLED[slot].store(false, Ordering::Release);
        RETIRE_PENDING.fetch_and(!bit, Ordering::Release);
    }
    // The next UI tick runs the detached feature's STOP callback before loading
    // a queued replacement.
    if !had_retirements { crate::plugin_live::tick(); }
    let mut live_mask = crate::plugin_live::probing_mask();
    let n = SCAN_TICKS.load(Ordering::Acquire) + 1;
    if n < SCAN_PERIOD && live_mask == 0 {
        SCAN_TICKS.store(n, Ordering::Release);
        if had_retirements { sync_feature_providers(); }
        return;
    }
    SCAN_TICKS.store(0, Ordering::Release);

    let visible = plugin_host::page_count();
    let mut slot = 0usize;
    while slot < PLUGIN_MAX {
        // 已被自动禁用的不再探测（重启才清）。
        if !needs_restart(slot) && !retiring(slot) && !crate::plugin_live::writing_snapshot(slot) {
            let _ = probe(slot);
        }
        slot += 1;
    }
    // 探测完再绑定页槽位：只有握手通过（READY）的插件才值得下发 BIND_PAGE。
    // 这一步早先完全没有调用点 —— 于是原生插件即使握手成功也不会认领页槽位，
    // 状态块里 pages 永远是 0，插件自己的页面永远不会出现。
    bind_pages();
    sync_feature_providers();
    if live_mask != 0 { crate::plugin_loader::rescan_next_tick(); }
    let live_changed = live_mask != 0;
    while live_mask != 0 {
        let slot = live_mask.trailing_zeros() as usize;
        live_mask &= live_mask - 1;
        crate::plugin_live::probed(slot, is_ready(slot) && !needs_restart(slot));
    }
    if live_changed || visible != plugin_host::page_count() {
        crate::plugin_menu::refresh_entries();
    }
}

unsafe fn sync_feature_providers() {
    crate::connect_log::sync_provider();
    #[cfg(target_arch = "arm")]
    {
        crate::file_manager::sync_provider();
        crate::icon_pack_animation::sync_provider();
        crate::appmgr::sync_provider();
        crate::nsh_memory::sync_provider();
        crate::btpan::sync_provider();
        crate::font_hot::sync_provider();
    }
}

/// 给已就绪的插件绑定页槽位。
///
/// 页描述符在开机时由宿主一次性交给 `register_app`，插件只是"认领"一个
/// 已预留的槽位（见 `plugin_abi` 头部关于 register_app 一次性约束的说明）。
pub(crate) unsafe fn bind_pages() {
    let mut slot = 0usize;
    while slot < PLUGIN_MAX {
        if READY[slot].load(Ordering::Acquire) {
            let pid = plugin_host::PLUGIN_PID_BASE + slot as u32;
            let bound_slot = if NAMED[slot].load(Ordering::Acquire) {
                BOUND_SLOT[slot].load(Ordering::Acquire)
            } else { 0 };
            let _ = send(slot, PluginCommand::new(cmd::BIND_PAGE, pid, bound_slot));
        }
        slot += 1;
    }
}

/// 请求某个插件刷新。
pub(crate) unsafe fn request_refresh(slot: usize, content: u32, anchor: u32) -> bool {
    if !is_ready(slot) { return false; }
    if NAMED[slot].load(Ordering::Acquire) {
        let addr = PAGE_CALLBACK[slot].load(Ordering::Acquire);
        if addr == 0 { return false; }
        let mount: plugin_abi::PageCallback = core::mem::transmute(addr as usize);
        return mount(content, anchor) != 0;
    }
    let pid = plugin_host::PLUGIN_PID_BASE + slot as u32;
    send(slot, PluginCommand::new(cmd::REFRESH, pid, 0))
}

/// Feature callbacks are dispatched by the UI owner after the node read completes.
pub(crate) unsafe fn feature(id: &[u8]) -> Option<plugin_abi::FeatureCallback> {
    for slot in 0..PLUGIN_MAX {
        let addr = FEATURE_CALLBACK[slot].load(Ordering::Acquire);
        if addr != 0 && is_ready(slot)
            && plugin_host::plugin(slot).is_some_and(|p| p.id_str() == id)
        {
            return Some(core::mem::transmute::<usize, plugin_abi::FeatureCallback>(addr as usize));
        }
    }
    None
}
