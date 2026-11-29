#![allow(dead_code,static_mut_refs)]
//! Corona 模糊的三态算法配置 + 后台提交/轮询。
//!
//! 生产侧在 `53c5fec6` 之后把「开/关 + 独立 V2 开关」合并成了一个单字节状态:
//! 0=关闭, 1/2/3 = 开启且算法号 = 值-1 (见 corona_blur.rs 顶部注释)。因此旧
//! harness 用的 toggle_v2()/v2_enabled()/set_v2_enabled() 已经不存在, 这里改用
//! 现在的 set_enabled()/set_algo()/algo()/active() 断言同一组行为:
//!   - 打开模糊但未选算法 -> active() 为真、algo() 保持默认
//!   - 选算法顺带打开模糊, 且三个算法互斥
//!   - 忙时提交返回 -2145 且不落盘, 之后重试成功
//!   - 关掉后配置归零
use std::cell::RefCell;

#[derive(Default)]
struct State {
    /// ALGO_CONFIG 单字节 + 旧版 LEGACY_V2_CONFIG 单字节。
    files: [u8; 2],
    mounts: u32,
    algorithm: u32,
    mask: u32,
    busy: bool,
    buttons: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

mod fw_api {
    pub mod oflag {
        pub const RDONLY: u32 = 0;
        pub const WRONLY: u32 = 1;
        pub const CREAT: u32 = 2;
    }
    /// fd 3 = 新的 blur_algo.cfg, fd 4 = 旧版 blur_v2.cfg。
    pub unsafe fn open(p: *const u8, _: u32, _: u32) -> i32 {
        if std::ffi::CStr::from_ptr(p.cast())
            .to_bytes()
            .ends_with(b"/blur_v2.cfg")
        {
            4
        } else {
            3
        }
    }
    pub unsafe fn read(fd: i32, p: *mut u8, _: u32) -> i32 {
        *p = super::state(|s| s.files[(fd - 3) as usize]);
        1
    }
    pub unsafe fn write(fd: i32, p: *const u8, _: u32) -> i32 {
        super::state(|s| s.files[(fd - 3) as usize] = *p);
        1
    }
    pub unsafe fn close(_: i32) {}
}

mod background_home {
    pub unsafe fn remount() {
        super::state(|s| s.mounts += 1);
    }
}
mod blur_params {
    pub unsafe fn apply() {}
}
mod cc_buttons_config {
    pub unsafe fn enabled() -> bool {
        true
    }
}

#[path = "../src/corona_blur.rs"]
mod controller;

#[no_mangle]
extern "C" fn chaos_blur_select_algorithm(v: u32) -> i32 {
    state(|s| {
        if s.busy {
            return -2145;
        }
        s.algorithm = v;
        0
    })
}
#[no_mangle]
extern "C" fn chaos_corona_backgrounds_commit(_: u32, mask: u32) -> i32 {
    state(|s| s.mask = mask);
    0
}
#[no_mangle]
extern "C" fn chaos_corona_backgrounds_poll() {}
#[no_mangle]
extern "C" fn chaos_blur_control_buttons_set(v: u32) {
    state(|s| s.buttons = v != 0);
}
#[no_mangle]
extern "C" fn chaos_corona_set_scene(_: u32) {}
#[no_mangle]
extern "C" fn chaos_corona_blur_available() -> u32 {
    1
}
#[no_mangle]
extern "C" fn chaos_corona_backgrounds_pending() -> u32 {
    0
}
#[no_mangle]
extern "C" fn chaos_corona_backgrounds_idle() -> i32 {
    1
}
#[no_mangle]
extern "C" fn chaos_corona_backgrounds_owned() -> u32 {
    1
}
#[no_mangle]
extern "C" fn chaos_corona_diagnostics(_: *mut u8, _: u32) -> u32 {
    0
}

#[test]
fn independent_choices_persist_switch_algorithm_and_defer_when_busy() {
    unsafe {
        // 初始: 无配置文件 -> 关闭, 算法号保持默认(原生)。
        assert!(!controller::active());
        assert_eq!(controller::algo(), controller::ALGO_NATIVE);

        // 只开开关不选算法: 生效但算法不动, 落盘为 1(= 算法号 0)。
        controller::set_enabled(true);
        assert!(controller::enabled());
        assert!(controller::active());
        assert_eq!(controller::algo(), controller::ALGO_NATIVE);
        state(|s| assert_eq!(s.files[0], 1));

        assert_eq!(controller::backgrounds_commit(true, 15), 0);
        state(|s| {
            assert_eq!(s.algorithm, 0);
            assert_eq!(s.mask, 15);
        });

        // 选 V2: 顺带打开, 落盘 2 (= 算法号 1 + 1)。
        controller::set_algo(controller::ALGO_V2);
        assert!(controller::active());
        assert_eq!(controller::algo(), controller::ALGO_V2);
        state(|s| assert_eq!(s.files[0], 2));

        // 轮询会把「算法 != 0 且按钮配置开」推给 C 侧。
        controller::backgrounds_poll();
        state(|s| assert!(s.buttons));

        // 忙时: 提交返回 -2145, 且不改变已落盘的算法。
        state(|s| s.busy = true);
        assert_eq!(controller::backgrounds_commit(true, 5), -2145);
        state(|s| {
            assert_eq!(s.algorithm, controller::ALGO_V2);
            s.busy = false;
        });
        assert_eq!(controller::backgrounds_commit(true, 5), 0);
        state(|s| {
            assert_eq!(s.algorithm, controller::ALGO_V2);
            assert_eq!(s.mask, 5);
        });

        // 三个算法互斥: 切到 V3 后算法号就只记 V3。
        controller::set_algo(controller::ALGO_V3);
        assert_eq!(controller::algo(), controller::ALGO_V3);
        state(|s| assert_eq!(s.files[0], 3));

        // 原生算法下轮询应当把按钮关掉(algo()==0)。
        controller::set_algo(controller::ALGO_NATIVE);
        assert_eq!(controller::algo(), controller::ALGO_NATIVE);
        controller::backgrounds_poll();
        state(|s| assert!(!s.buttons));

        // 关闭: active() 为假, 落盘 0。
        controller::set_enabled(false);
        assert!(!controller::active());
        state(|s| assert_eq!(s.files[0], 0));
    }
}
