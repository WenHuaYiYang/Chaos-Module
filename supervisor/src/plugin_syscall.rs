//! VM 插件的系统调用白名单。
//!
//! ## 为什么需要这一层
//!
//! VM 插件要能做实际功能（改亮度、切翻转、清缓存……），就必须能影响系统状态。
//! 但**绝不能给它固件地址** —— 手环没有 MMU，一个错误的指针写入就是整机复位，
//! 而且这种崩溃在用户机器上极难诊断。
//!
//! 所以这里的设计是：
//!
//! ```text
//! 插件字节码             宿主（本模块）                真实实现
//! SYS_CALL 0x0001  ──▶  查白名单 + 校验能力位  ──▶  dimmer_timeout::save()
//!                       不在表里 / 无能力 → 返回 0，不执行
//! ```
//!
//! 插件只能报"调用号"，永远拿不到地址。加新功能 = 在表里加一行，
//! ISA 不用动。
//!
//! ## 能力位
//!
//! 每个调用项带一个 `cap`（对应 `plugin_host::cap::*`）。插件必须持有该能力位
//! 才允许调用 —— 这样"用户勾了哪些权限"才真正决定"插件能干什么"。
//! 没有能力位要求的项用 `cap::NONE`（恒为 0，任何人都能调，只用于只读查询）。
//!
//! ## 调用号分配
//!
//! 按功能域分段，便于以后扩展：
//!
//! | 段 | 用途 |
//! |---|---|
//! | 0x00xx | 只读查询（不需要能力位） |
//! | 0x01xx | 显示类（亮度、息屏、翻转） |
//! | 0x02xx | 输入类（触控、灵动点、震动） |
//! | 0x03xx | 系统类（日志级别、缓存清理） |
//! | 0x04xx | 字体/图标（高危，需要对应能力位） |

use crate::plugin_host::cap;
use crate::*;

/// 一个系统调用项。
pub(crate) struct Syscall {
    /// 调用号（VM 的 `SYS_CALL` operand）。
    pub id: u32,
    /// 需要的能力位；0 = 无需授权（只读查询）。
    pub cap: u32,
    /// 名字（诊断用，`debug_info` 会打印）。
    pub name: &'static [u8],
    /// 实际实现。返回 u32 作为 VM 可见的结果。
    pub run: unsafe fn() -> u32,
}

/// 白名单表。
///
/// **只放已经存在、已经在用的实现** —— 不在这里现写新逻辑，避免把未验证的
/// 固件调用引进 VM 路径。每项都指向一个现成的 `pub(crate)` 函数。
pub(crate) static SYSCALLS: &[Syscall] = &[
    // ===== 0x00xx 只读查询（无能力位要求）=====
    Syscall {
        id: 0x0001,
        cap: 0,
        name: b"version\0",
        // 返回 ISA 版本，插件可用它判断宿主支持哪些调用。
        run: || 1,
    },
    Syscall {
        id: 0x0002,
        cap: 0,
        name: b"uptime_ms\0",
        run: || unsafe { fw_api::capture_now_ms() },
    },
    // ===== 0x01xx 显示类 =====
    Syscall {
        id: 0x0101,
        cap: cap::SETTINGS_WRITE,
        name: b"bright_get\0",
        run: || unsafe { st_rd!(BRIGHT_VAL) },
    },
    Syscall {
        id: 0x0102,
        cap: cap::SETTINGS_WRITE,
        name: b"rotation_toggle\0",
        run: || unsafe {
            let on = crate::screen_rotation::toggle();
            if on { 1 } else { 0 }
        },
    },
    Syscall {
        id: 0x0103,
        cap: cap::SETTINGS_WRITE,
        name: b"rotation_get\0",
        run: || unsafe {
            if crate::screen_rotation::enabled() { 1 } else { 0 }
        },
    },
    // ===== 0x02xx 输入类 =====
    Syscall {
        id: 0x0201,
        cap: cap::SETTINGS_WRITE,
        name: b"palm_toggle\0",
        run: || unsafe {
            crate::touch_palm::toggle();
            if crate::touch_palm::enabled() { 1 } else { 0 }
        },
    },
    Syscall {
        id: 0x0202,
        cap: cap::SETTINGS_WRITE,
        name: b"palm_get\0",
        run: || unsafe {
            if crate::touch_palm::enabled() { 1 } else { 0 }
        },
    },
    // ===== 0x03xx 系统类 =====
    Syscall {
        id: 0x0301,
        cap: cap::SETTINGS_WRITE,
        name: b"log_level_get\0",
        run: || unsafe { crate::log_level::mask() as u32 },
    },
    Syscall {
        id: 0x0302,
        cap: cap::SETTINGS_WRITE,
        name: b"cache_clean\0",
        // 只置请求标志，真正的清理由 UI tick 执行 —— 与设置页那条路径完全一致
        // （`settings.rs:207` 也是 `st_wr!(CC_REQ, 1)`）。这里可能在事件回调
        // 上下文，直接调 `clean()` 会遍历删除文件，属于已知的崩溃轴。
        run: || unsafe {
            st_wr!(crate::cacheclean::CC_REQ, 1);
            1
        },
    },
];

/// 查表：调用号 → 表项。没有就返回 None。
pub(crate) fn lookup(id: u32) -> Option<&'static Syscall> {
    SYSCALLS.iter().find(|s| s.id == id)
}

/// 执行一个系统调用。
///
/// `granted` 是插件的能力位掩码。返回 0 表示"被拒或失败"，VM 侧应把它当作
/// 未知/失败处理 —— 不抛错，让插件自己决定怎么显示。
pub(crate) unsafe fn dispatch(id: u32, granted: u32) -> u32 {
    let Some(call) = lookup(id) else { return 0 };
    // 能力位门：表项要求的能力位必须全在 granted 里。
    if call.cap != 0 && granted & call.cap != call.cap { return 0; }
    (call.run)()
}

// ===== SYS_SET / SYS_GET 的键白名单 =====
//
// 与 `SYS_CALL` 分开：这两个是"单值读写"，用于开关类设置。
// key 是白名单编号，不是固件地址。

/// 可写的系统键。
pub(crate) struct SysKey {
    pub key: u32,
    pub cap: u32,
    pub name: &'static [u8],
    /// 写入实现，返回 1 = 成功。
    pub set: unsafe fn(u32) -> u32,
    /// 读取实现。
    pub get: unsafe fn() -> u32,
}

pub(crate) static SYS_KEYS: &[SysKey] = &[
    SysKey {
        key: 0x0001,
        cap: cap::SETTINGS_WRITE,
        name: b"log_level\0",
        set: |v| unsafe { crate::log_level::set(v as u8); 1 },
        get: || unsafe { crate::log_level::mask() as u32 },
    },
    SysKey {
        key: 0x0002,
        cap: cap::SETTINGS_WRITE,
        name: b"palm_off\0",
        set: |v| unsafe {
            // 只接受"当前状态 != 目标状态"时才翻转，避免重复 toggle。
            let want = v != 0;
            if crate::touch_palm::enabled() != want { crate::touch_palm::toggle(); }
            1
        },
        get: || unsafe { if crate::touch_palm::enabled() { 1 } else { 0 } },
    },
    SysKey {
        key: 0x0003,
        cap: cap::SETTINGS_WRITE,
        name: b"rotation\0",
        set: |v| unsafe {
            let want = v != 0;
            if crate::screen_rotation::enabled() != want {
                crate::screen_rotation::toggle();
            }
            1
        },
        get: || unsafe { if crate::screen_rotation::enabled() { 1 } else { 0 } },
    },
];

pub(crate) fn key_lookup(key: u32) -> Option<&'static SysKey> {
    SYS_KEYS.iter().find(|k| k.key == key)
}

/// 写一个系统键。返回 1 = 成功。
pub(crate) unsafe fn set(key: u32, value: u32, granted: u32) -> u32 {
    let Some(k) = key_lookup(key) else { return 0 };
    if k.cap != 0 && granted & k.cap != k.cap { return 0; }
    (k.set)(value)
}

/// 读一个系统键。返回 0 = 读不到（与"值为 0"不可区分，插件应避免把 0 当有效值）。
pub(crate) unsafe fn get(key: u32, granted: u32) -> u32 {
    let Some(k) = key_lookup(key) else { return 0 };
    if k.cap != 0 && granted & k.cap != k.cap { return 0; }
    (k.get)()
}
