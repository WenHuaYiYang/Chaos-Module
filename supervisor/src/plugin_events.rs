//! 插件事件分发：把宿主采样到的系统状态变化，变成订阅了该事件的插件的一次重跑。
//!
//! 为什么不在 eventbus 回调里直接跑插件：那是固件的派发线程/写回调上下文，
//! 在里面跑字节码、碰页面对象树都会踩到已经验证过的崩溃轴。这里的做法是
//! **在 UI tick 里比对上一拍与这一拍的采样值**，只在边沿时才给插件排一次重建
//! 请求 —— 分发本身不碰任何对象树，重建仍然走框架统一的 dirty 总线。
//!
//! 订阅位来自插件清单（`events=`），与手机端 `PluginEvent` 的位序一一对应。
//! 未订阅的插件不会被叫醒，这是"能力位不是装饰"的落地点之一。
use core::sync::atomic::{AtomicU32, Ordering};

use crate::plugin_host::{self, evbit, PLUGIN_MAX, PLUGIN_PID_BASE};

/// 上一次采样值。初值取 0xFFFF_FFFF（"未知"），保证第一拍不会误报一次边沿。
static LAST_SCREEN: AtomicU32 = AtomicU32::new(0xFFFF_FFFF);
static LAST_BATTERY: AtomicU32 = AtomicU32::new(0xFFFF_FFFF);

/// 电量变化的最小步长（百分点）。每 1% 都重跑一次插件页太浪费，
/// 而且电量本来就有 ±1 的抖动；5% 对"电量卡片"这类用途足够了。
const BATTERY_STEP: u32 = 5;

/// 由 UI tick 调用：比对边沿并唤醒订阅者。
pub(crate) fn tick() {
    // 屏幕状态：OFF/AOD/ON 三态，任一变化都算一次边沿。
    let screen = crate::plugin_host::event_value(hostkey_screen()).unwrap_or(0xFFFF_FFFF);
    let screen_changed = swap_and_diff(&LAST_SCREEN, screen);

    // 电量：只有跨过 BATTERY_STEP 的整数倍才当成一次变化。
    let battery = crate::plugin_host::event_value(hostkey_battery()).unwrap_or(0xFFFF_FFFF);
    let battery_changed = {
        let last = LAST_BATTERY.load(Ordering::Acquire);
        if battery == 0xFFFF_FFFF {
            false
        } else if last == 0xFFFF_FFFF {
            LAST_BATTERY.store(battery, Ordering::Release);
            false
        } else if battery.abs_diff(last) >= BATTERY_STEP || (battery == 100 && last != 100) {
            LAST_BATTERY.store(battery, Ordering::Release);
            true
        } else {
            false
        }
    };

    if !screen_changed && !battery_changed { return; }

    // 只叫醒订阅了对应事件、且当前健康的插件。
    // 重跑时机沿用点击那条路：先跑一次让插件把新值写进 KV（或至少完成副作用），
    // 再排一次整页重建，绝不在这一拍里直接碰对象树。
    for i in 0..PLUGIN_MAX {
        let p = match plugin_host::plugin(i) {
            Some(p) => p,
            None => continue,
        };
        if !p.healthy() { continue; }
        let wake = (screen_changed && p.events & evbit::SCREEN != 0)
            || (battery_changed && p.events & evbit::BATTERY != 0)
            || p.events & evbit::HEARTBEAT != 0;
        if !wake { continue; }
        unsafe { crate::render_req(PLUGIN_PID_BASE + i as u32); }
    }
}

fn swap_and_diff(cell: &AtomicU32, value: u32) -> bool {
    let last = cell.swap(value, Ordering::AcqRel);
    last != 0xFFFF_FFFF && last != value
}

const fn hostkey_screen() -> u32 { crate::plugin_host::hostkey::SCREEN_STATE }
const fn hostkey_battery() -> u32 { crate::plugin_host::hostkey::BATTERY }
