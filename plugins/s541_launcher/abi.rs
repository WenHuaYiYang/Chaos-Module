pub const REVISION: u32 = 1;
pub const GET_ENABLED: u32 = 1;
pub const TICK: u32 = 3;
pub const PENDING: u32 = 4;
pub const STOP: u32 = 5;

#[repr(C)]
pub struct Anchor {
    pub button: u32,
    pub x: i32,
    pub y: i32,
}

macro_rules! s541_services {
    ($emit:ident) => {
        $emit! {
            open(path: *const u8, flags: u32, mode: u32) -> i32 = fw_api::open;
            close(fd: i32) -> i32 = fw_api::close;
            read(fd: i32, out: *mut u8, size: u32) -> i32 = fw_api::read;
            write(fd: i32, input: *const u8, size: u32) -> i32 = fw_api::write;
            capture_mkdir_path(path: *const u8) -> i32 = fw_api::capture_mkdir_path;
            capture_now_ms() -> u32 = fw_api::capture_now_ms;
            screen_is_on() -> bool = fw_api::screen_is_on;
            top_app_id() -> u32 = fw_api::top_app_id;
            honeycomb_enabled() -> bool = honeycomb::enabled;
            set_honeycomb(on: bool) -> () = honeycomb::set_enabled;
            safe_ptr(object: u32) -> bool = mem::safe_ptr;
            launcher() -> u32 = native::launcher;
            visible(grid: u32) -> bool = native::visible;
            s541_supported(grid: u32) -> bool = native::s541_supported;
            parent(object: u32) -> u32 = native::parent;
            current_target(event: u32) -> u32 = native::current_target;
            s541_preference() -> u32 = native::s541_preference;
            s541_select(preference: u32) -> bool = native::s541_select;
            s541_anchor(grid: u32, out: *mut Anchor) -> bool = write_anchor;
            obj_create(parent: u32, options: u32) -> u32 = fw_api::obj_create;
            obj_delete(object: u32) -> () = fw_api::obj_delete;
            obj_is_child_of(parent: u32, child: u32) -> bool = fw_api::obj_is_child_of;
            obj_clear_box_spacing(object: u32) -> () = fw_api::obj_clear_box_spacing;
            obj_clear_scrollable(object: u32) -> () = fw_api::obj_clear_scrollable;
            obj_set_size_wh(object: u32, w: u32, h: u32) -> u32 = fw_api::obj_set_size_wh;
            obj_add_flag(object: u32, flag: u32) -> () = fw_api::obj_add_flag;
            obj_clear_flag(object: u32, flag: u32) -> () = fw_api::obj_clear_flag;
            obj_align(object: u32, align: u32, x: i32, y: i32) -> u32 = fw_api::obj_align;
            obj_align_to(object: u32, other: u32, align: u32, x: i32, y: i32) -> u32 = fw_api::obj_align_to;
            obj_add_event(object: u32, cb: u32, event: u32, data: u32) -> u32 = fw_api::obj_add_event;
            obj_invalidate(object: u32) -> () = fw_api::obj_invalidate;
            obj_set_local_style_prop(object: u32, prop: u32, value: u32, sel: u32) -> () = fw_api::obj_set_local_style_prop;
            fw_style_get_prop(object: u32, sel: u32, prop: u32) -> u32 = fw_api::fw_style_get_prop;
            event_get_code(event: u32) -> u32 = fw_api::event_get_code;
            event_user_data(event: u32) -> u32 = fw_api::event_user_data;
            background_image_create(parent: u32) -> u32 = fw_api::background_image_create;
            background_image_set_source(image: u32, source: u32) -> () = fw_api::background_image_set_source;
            background_set_opa(object: u32, opacity: u32) -> () = fw_api::background_set_opa;
            fw_img_free_by_path(desc: u32) -> () = fw_api::fw_img_free_by_path;
            s541_clean_pixels(pixels: *const u8, size: u32) -> () = fw_api::s541_clean_pixels;
            s541_frame_idle() -> bool = fw_api::s541_frame_idle;
            s541_cached_region(out: *mut [u8; 5184], x: u32, y: u32) -> bool = read_cached_region;
            row_create(parent: u32, label: *const u8, sub: *const u8, trailing: u32) -> u32 = fw_api::row_create;
            row_update(row: u32, a1: *const u8, label: *const u8, sub: *const u8, badge: i32, selected: u8) -> i32 = fw_api::row_update;
        }
    }
}
pub(crate) use s541_services;

macro_rules! define_api {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty = $path:path;)*) => {
        #[repr(C)]
        pub struct Api {
            pub revision: u32,
            $(pub $name: unsafe extern "C" fn($($ty),*) -> $ret,)*
        }
    };
}
s541_services!(define_api);
