//! Bridge between the existing settings pages and the optional overlay module.
use crate::{fw_api, plugin_abi::FeatureCallback, plugin_native};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicU32, Ordering};

#[path = "../../plugins/floating_ball/abi.rs"]
mod abi;
#[path = "floating_ball/model.rs"]
#[allow(dead_code)]
pub(crate) mod model;
use model::{Config, CONFIG_LEN};

pub(crate) const PLUGIN_ID: &[u8] = b"floatingball";
static STOP_REQUEST: AtomicU32 = AtomicU32::new(0);

unsafe fn read_file(fd: i32, out: *mut u8, count: u32) -> i32 {
    fw_api::nsh_read(fd, core::slice::from_raw_parts_mut(out, count as usize))
}
unsafe fn write_file(fd: i32, data: *const u8, count: u32) -> i32 {
    fw_api::nsh_write(fd, core::slice::from_raw_parts(data, count as usize))
}
unsafe fn battery_percent() -> u32 {
    fw_api::battery_percent().map_or(u32::MAX, u32::from)
}
unsafe fn write_local_time(out: *mut [i32; 11]) -> bool {
    let Some(time) = fw_api::local_time_now() else { return false; };
    out.write(time);
    true
}
unsafe fn write_event_point(event: u32, out: *mut [i32; 2]) {
    let point = fw_api::honeycomb::point(event);
    out.write([point.x, point.y]);
}
fn request_screenshot() -> i32 {
    crate::capture::request_shot_now().err().unwrap_or(0)
}
fn read_capture_state() -> u8 {
    crate::capture::state() as u8
}

macro_rules! bind_services {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty = $path:path;)*) => {
        $(unsafe extern "C" fn $name($($arg: $ty),*) -> $ret { $path($($arg),*) })*
        static API: abi::Api = abi::Api { revision: abi::REVISION, $($name,)* };
    };
}
abi::services!(bind_services);

unsafe fn call(callback: FeatureCallback, command: u32, config: Option<&mut [u8; CONFIG_LEN]>) -> u32 {
    let (config, config_len) = config
        .map_or((null_mut(), 0), |bytes| (bytes.as_mut_ptr(), CONFIG_LEN as u32));
    let request = abi::Request { api: &API, config, config_len };
    callback((&request as *const abi::Request).cast(), command)
}
pub(crate) unsafe fn attach(callback: FeatureCallback) {
    call(callback, abi::ATTACH, None);
}
pub(crate) fn request_stop(callback: u32) {
    STOP_REQUEST.store(callback, Ordering::Release);
}
pub(crate) unsafe fn tick() {
    let stop = STOP_REQUEST.swap(0, Ordering::AcqRel);
    if stop != 0 {
        call(core::mem::transmute::<usize, FeatureCallback>(stop as usize), abi::STOP, None);
    }
    if let Some(callback) = plugin_native::feature(PLUGIN_ID) {
        call(callback, abi::TICK, None);
    }
}
pub(crate) unsafe fn busy() -> bool {
    STOP_REQUEST.load(Ordering::Acquire) != 0 || plugin_native::feature(PLUGIN_ID)
        .is_some_and(|callback| call(callback, abi::BUSY, None) != 0)
}
pub(crate) unsafe fn config() -> Config {
    let Some(callback) = plugin_native::feature(PLUGIN_ID) else { return Config::DEFAULT; };
    let mut bytes = [0; CONFIG_LEN];
    if call(callback, abi::GET_CONFIG, Some(&mut bytes)) == 0 { return Config::DEFAULT; }
    Config::decode(&bytes).unwrap_or(Config::DEFAULT)
}
pub(crate) unsafe fn update(config: Config) -> bool {
    plugin_native::feature(PLUGIN_ID)
        .is_some_and(|callback| call(callback, abi::SET_CONFIG, Some(&mut config.encode())) != 0)
}
pub(crate) unsafe fn battery_level() -> Option<u8> {
    let callback = plugin_native::feature(PLUGIN_ID)?;
    u8::try_from(call(callback, abi::BATTERY, None)).ok().filter(|&value| value <= 100)
}
pub(crate) unsafe fn save_failed() -> bool {
    plugin_native::feature(PLUGIN_ID)
        .is_some_and(|callback| call(callback, abi::SAVE_FAILED, None) != 0)
}
