pub const REVISION: u32 = 1;
pub const ATTACH: u32 = 1;
pub const TICK: u32 = 2;
pub const STOP: u32 = 3;
pub const BUSY: u32 = 4;
pub const GET_CONFIG: u32 = 5;
pub const SET_CONFIG: u32 = 6;
pub const BATTERY: u32 = 7;
pub const SAVE_FAILED: u32 = 8;

#[repr(C)]
pub struct Request {
    pub api: *const Api,
    pub config: *mut u8,
    pub config_len: u32,
}

macro_rules! services {
    ($emit:ident) => {
        $emit! {
            open(path: *const u8, flags: u32, mode: u32) -> i32 = fw_api::open;
            close(fd: i32) -> i32 = fw_api::close;
            read(fd: i32, out: *mut u8, count: u32) -> i32 = read_file;
            write(fd: i32, data: *const u8, count: u32) -> i32 = write_file;
            fs_remove(path: *const u8) -> i32 = fw_api::fs_remove;
            capture_result(rc: i32) -> i32 = fw_api::capture_result;
            capture_mkdir_path(path: *const u8) -> i32 = fw_api::capture_mkdir_path;
            capture_rename(old: *const u8, new: *const u8) -> i32 = fw_api::capture_rename;
            capture_now_ms() -> u32 = fw_api::capture_now_ms;
            screen_is_on() -> bool = fw_api::screen_is_on;
            top_app_id() -> u32 = fw_api::top_app_id;
            watchface_is_on() -> u32 = fw_api::watchface_is_on;
            page_stack_depth() -> u32 = fw_api::page_stack_depth;
            floating_ball_home() -> bool = fw_api::floating_ball_home;
            battery_percent_encoded() -> u32 = battery_percent;
            local_time(out: *mut [i32; 11]) -> bool = write_local_time;
            brightness_apply_raw(value: u32) -> () = fw_api::brightness_apply_raw;
            brightness_get_target() -> u32 = fw_api::brightness_get_target;
            brightness_get_auto_adjustment() -> u32 = fw_api::brightness_get_auto_adjustment;
            brightness_set_auto_adjustment(on: u32) -> () = fw_api::brightness_set_auto_adjustment;
            vibration_muted() -> bool = fw_api::vibration_muted;
            vibration_set_muted(on: bool) -> () = fw_api::vibration_set_muted;
            screen_timeout_ms() -> u32 = fw_api::screen_timeout_ms;
            screen_timeout_refresh() -> () = fw_api::screen_timeout_refresh;
            screen_timeout_set(ms: u32) -> () = fw_api::screen_timeout_set;
            toggle_rotation() -> bool = crate::screen_rotation::toggle;
            shot_state() -> u8 = crate::capture::shot_state;
            request_shot() -> i32 = request_screenshot;
            capture_state() -> u8 = read_capture_state;
            toggle_recording() -> () = crate::capture::toggle_recording;
            render_req(pid: u32) -> () = crate::render_req;
            nav_goto(pid: u32, data: u32) -> () = crate::ui::nav_goto;
            safe_ptr(object: u32) -> bool = crate::mem::safe_ptr;
            display_default() -> u32 = fw_api::display_default;
            display_top_layer(display: u32) -> u32 = fw_api::display_top_layer;
            obj_create(parent: u32, options: u32) -> u32 = fw_api::obj_create;
            obj_delete(object: u32) -> () = fw_api::obj_delete;
            obj_is_child_of(parent: u32, child: u32) -> bool = fw_api::obj_is_child_of;
            obj_clear_box_spacing(object: u32) -> () = fw_api::obj_clear_box_spacing;
            obj_set_size_wh(object: u32, w: u32, h: u32) -> u32 = fw_api::obj_set_size_wh;
            obj_add_flag(object: u32, flag: u32) -> () = fw_api::obj_add_flag;
            obj_clear_flag(object: u32, flag: u32) -> () = fw_api::obj_clear_flag;
            obj_align(object: u32, align: u32, x: i32, y: i32) -> u32 = fw_api::obj_align;
            obj_align_to(object: u32, base: u32, align: u32, x: i32, y: i32) -> u32 = fw_api::obj_align_to;
            obj_add_event(object: u32, cb: u32, event: u32, data: u32) -> u32 = fw_api::obj_add_event;
            obj_set_style_text_font(object: u32, face: u32, sel: u32) -> u32 = fw_api::obj_set_style_text_font;
            obj_set_local_style_prop(object: u32, prop: u32, value: u32, sel: u32) -> () = fw_api::obj_set_local_style_prop;
            obj_style_color(object: u32, rgb: u32, sel: u32) -> u32 = fw_api::obj_style_color;
            event_get_code(event: u32) -> u32 = fw_api::event_get_code;
            event_user_data(event: u32) -> u32 = fw_api::event_user_data;
            event_point(event: u32, out: *mut [i32; 2]) -> () = write_event_point;
            label_create(parent: u32) -> u32 = fw_api::label_create;
            label_set_text(object: u32, text: *const u8) -> u32 = fw_api::label_set_text;
            label_apply_defaults(object: u32, sel: u32) -> () = fw_api::label_apply_defaults;
            fw_mfont_create_named(name: *const u8, size: u32, flags: u32) -> u32 = fw_api::fw_mfont_create_named;
            background_image_create(parent: u32) -> u32 = fw_api::background_image_create;
            background_image_set_source(image: u32, source: u32) -> () = fw_api::background_image_set_source;
            background_image_set_pivot(image: u32, x: i32, y: i32) -> () = fw_api::background_image_set_pivot;
            image_set_scale(image: u32, x: i32, y: i32) -> () = fw_api::image_set_scale;
            background_set_opa(object: u32, opacity: u32) -> () = fw_api::background_set_opa;
            fw_img_free_by_path(desc: u32) -> () = fw_api::fw_img_free_by_path;
            s541_clean_pixels(pixels: *const u8, size: u32) -> () = fw_api::s541_clean_pixels;
            s541_frame_idle() -> bool = fw_api::s541_frame_idle;
            timer_create(cb: u32, period: u32, data: u32) -> u32 = fw_api::timer_create;
            timer_period_of(timer: u32) -> u32 = fw_api::timer_period_of;
            timer_set_period(timer: u32, period: u32) -> () = fw_api::timer_set_period;
            row_create(parent: u32, text: *const u8, sub: *const u8, trailing: u32) -> u32 = fw_api::row_create;
        }
    }
}
pub(crate) use services;

macro_rules! define_api {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty = $path:path;)*) => {
        #[repr(C)]
        pub struct Api {
            pub revision: u32,
            $(pub $name: unsafe extern "C" fn($($ty),*) -> $ret,)*
        }
    };
}
services!(define_api);
