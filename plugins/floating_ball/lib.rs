#![no_std]
#![allow(static_mut_refs)]

mod abi;
#[path = "feature.rs"]
mod floating_ball;
mod overlay;
#[path = "../../supervisor/src/fw_api/align.rs"]
mod align;

use core::ffi::c_void;
use core::mem::MaybeUninit;
use core::ptr::null;
use floating_ball::model::{Config, CONFIG_LEN};

static mut API: *const abi::Api = null();
static mut ACTIVE: bool = false;

mod fw_api {
    macro_rules! import_services {
        ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty = $path:path;)*) => {
            $(pub(crate) unsafe fn $name($($arg: $ty),*) -> $ret {
                ((*super::API).$name)($($arg),*)
            })*
        };
    }
    super::abi::services!(import_services);
    pub(crate) use crate::align;

    pub const HOME_APP_ID: u32 = 16;
    pub const LV_OBJ_FLAG_CLICKABLE: u32 = 2;
    pub const LV_OBJ_FLAG_SCROLLABLE: u32 = 0x10;
    pub const LV_OBJ_FLAG_SCROLL_CHAIN: u32 = 0x300;
    pub const LV_OBJ_FLAG_GESTURE_BUBBLE: u32 = 0x8000;
    pub mod ev {
        pub const ALL: u32 = 0;
        pub const CLICKED: u32 = 7;
    }
    pub mod oflag {
        pub const RDONLY: u32 = 1;
        pub const WRONLY: u32 = 2;
        pub const CREAT: u32 = 4;
    }
    pub(crate) use crate::overlay as floating_ball;

    pub(crate) unsafe fn nsh_read(fd: i32, out: &mut [u8]) -> i32 {
        read(fd, out.as_mut_ptr(), out.len() as u32)
    }
    pub(crate) unsafe fn nsh_write(fd: i32, input: &[u8]) -> i32 {
        write(fd, input.as_ptr(), input.len() as u32)
    }
    pub(crate) unsafe fn battery_percent() -> Option<u8> {
        u8::try_from(battery_percent_encoded()).ok()
    }
    pub(crate) unsafe fn local_time_now() -> Option<[i32; 11]> {
        let mut out = super::MaybeUninit::uninit();
        local_time(out.as_mut_ptr()).then(|| out.assume_init())
    }
    pub(crate) mod honeycomb {
        pub(crate) unsafe fn point(event: u32) -> crate::floating_ball::model::Point {
            let mut point = [0; 2];
            super::event_point(event, &mut point);
            crate::floating_ball::model::Point { x: point[0], y: point[1] }
        }
    }
}

mod mem { pub(crate) use crate::fw_api::safe_ptr; }
mod screen_rotation { pub(crate) use crate::fw_api::toggle_rotation as toggle; }
mod page {
    pub enum Pid { FloatingBall = 58 }
}
use fw_api::render_req;

mod capture {
    pub(crate) use crate::fw_api::{shot_state, toggle_recording};
    pub enum State { Idle, Starting, Recording, Stopping }
    pub unsafe fn state() -> State {
        match crate::fw_api::capture_state() {
            1 => State::Starting,
            2 => State::Recording,
            3 => State::Stopping,
            _ => State::Idle,
        }
    }
    pub unsafe fn request_shot_now() -> Result<(), i32> {
        let rc = crate::fw_api::request_shot();
        if rc == 0 { Ok(()) } else { Err(rc) }
    }
}

unsafe extern "C" fn open_settings(_event: u32) {
    if ACTIVE { fw_api::nav_goto(page::Pid::FloatingBall as u32, 0); }
}

#[no_mangle]
pub unsafe extern "C" fn floating_ball_mount(content: u32, anchor: u32) -> u32 {
    if !ACTIVE || content == 0 || anchor == 0 { return 0; }
    let row = fw_api::row_create(content, "灵动点设置\0".as_ptr(), null(), 0);
    if row != 0 {
        fw_api::obj_align_to(row, anchor, align::OUT_BOTTOM_MID, 0, 8);
        fw_api::obj_add_event(row, open_settings as *const () as u32, fw_api::ev::CLICKED, 0);
    }
    row
}

#[no_mangle]
pub unsafe extern "C" fn floating_ball_feature(request: *const c_void, command: u32) -> u32 {
    let Some(request) = request.cast::<abi::Request>().as_ref() else { return 0; };
    let Some(api) = request.api.as_ref() else { return 0; };
    if api.revision != abi::REVISION { return 0; }
    API = api;
    match command {
        abi::ATTACH => {
            ACTIVE = true;
            floating_ball::resume();
            1
        }
        abi::STOP => {
            ACTIVE = false;
            floating_ball::pause();
            1
        }
        _ if !ACTIVE => 0,
        abi::TICK => {
            floating_ball::tick();
            1
        }
        abi::BUSY => floating_ball::busy() as u32,
        abi::BATTERY => floating_ball::battery_level().map_or(u32::MAX, u32::from),
        abi::SAVE_FAILED => floating_ball::save_failed() as u32,
        abi::GET_CONFIG | abi::SET_CONFIG if request.config_len == CONFIG_LEN as u32 => {
            let Some(bytes) = request.config.cast::<[u8; CONFIG_LEN]>().as_mut() else { return 0; };
            if command == abi::GET_CONFIG {
                *bytes = floating_ball::config().encode();
                1
            } else {
                Config::decode(bytes).is_some_and(|config| floating_ball::update(config)) as u32
            }
        }
        _ => 0,
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop { core::hint::spin_loop(); }
}
