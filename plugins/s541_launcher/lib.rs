#![no_std]
#![allow(static_mut_refs)]

mod abi;
mod feature;
#[path = "../../supervisor/src/cadence.rs"]
mod cadence;
#[path = "../../supervisor/src/s541_pixels.rs"]
mod s541_pixels;

use core::ffi::c_void;
use core::ptr::null;

static mut API: *const abi::Api = null();
static mut TOGGLE_REQUESTED: bool = false;
static mut ACTIVE: bool = false;

mod fw_api {
    use super::abi::{self, Anchor};

    macro_rules! import_services {
        ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty = $path:path;)*) => {
            $(pub(crate) unsafe fn $name($($arg: $ty),*) -> $ret {
                ((*super::API).$name)($($arg),*)
            })*
        };
    }
    abi::s541_services!(import_services);

    pub const HOME_APP_ID: u32 = 16;
    pub const LV_OBJ_FLAG_CLICKABLE: u32 = 2;
    pub const LV_OBJ_FLAG_GESTURE_BUBBLE: u32 = 0x8000;
    pub mod oflag {
        pub const RDONLY: u32 = 1;
        pub const WRONLY: u32 = 2;
        pub const CREAT: u32 = 4;
    }
    pub mod align { pub const TOP_LEFT: u32 = 1; }

    pub mod honeycomb {
        pub(crate) use super::{current_target, launcher, parent, s541_preference, s541_select, s541_supported, visible};
        pub(crate) unsafe fn s541_anchor(grid: u32) -> Option<(u32, i32, i32)> {
            let mut out = core::mem::MaybeUninit::uninit();
            if !super::s541_anchor(grid, out.as_mut_ptr()) { return None; }
            let out = out.assume_init();
            Some((out.button, out.x, out.y))
        }
    }
}

mod honeycomb {
    pub(crate) use crate::fw_api::{honeycomb_enabled as enabled, set_honeycomb as set_enabled};
}
mod honeycomb_layout {
    #[derive(PartialEq)]
    pub struct Point { pub x: i32, pub y: i32 }
}
mod mem {
    pub(crate) use crate::fw_api::safe_ptr;
    pub(crate) unsafe fn rd32(address: *const u32) -> u32 {
        core::ptr::read_volatile(address)
    }
}

unsafe extern "C" fn request_toggle(_event: u32) {
    if !ACTIVE { return; }
    TOGGLE_REQUESTED = !TOGGLE_REQUESTED;
}

#[no_mangle]
pub unsafe extern "C" fn s541_mount(content: u32, anchor: u32) -> u32 {
    if !ACTIVE || content == 0 || anchor == 0 { return 0; }
    let row = fw_api::row_create(content, "S541 控制按钮\0".as_ptr(), null(), 1);
    if row != 0 {
        fw_api::obj_align_to(row, anchor, 14, 0, 8);
        let selected = feature::enabled() ^ TOGGLE_REQUESTED;
        fw_api::row_update(row, null(), null(), null(), 0, selected as u8);
        // lvx_list_row_trailing on 3.101.043. VALUE_CHANGED belongs to the switch.
        let row_trailing: unsafe extern "C" fn(u32) -> u32 =
            core::mem::transmute(0x0C4C_8C61usize);
        let switch = row_trailing(row);
        if switch != 0 {
            fw_api::obj_add_event(switch, request_toggle as *const () as u32, 30, 0);
        }
    }
    row
}

#[no_mangle]
pub unsafe extern "C" fn s541_feature(api: *const c_void, command: u32) -> u32 {
    let Some(api) = api.cast::<abi::Api>().as_ref() else { return 0; };
    if api.revision != abi::REVISION { return 0; }
    API = api;
    match command {
        abi::GET_ENABLED => {
            ACTIVE = true;
            feature::enabled() as u32
        }
        abi::TICK if ACTIVE => {
            if TOGGLE_REQUESTED {
                TOGGLE_REQUESTED = false;
                feature::toggle();
            }
            feature::tick();
            0
        }
        abi::PENDING if ACTIVE => (TOGGLE_REQUESTED || feature::pending()) as u32,
        abi::STOP => {
            ACTIVE = false;
            TOGGLE_REQUESTED = false;
            feature::clear();
            0
        }
        _ => 0,
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop { core::hint::spin_loop(); }
}
