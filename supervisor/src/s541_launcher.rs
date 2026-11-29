//! UI-owner hooks for the optional Super Launcher module.
use crate::{fw_api, fw_api::honeycomb as native, honeycomb, mem};

#[path = "../../plugins/s541_launcher/abi.rs"]
mod abi;
use abi::{Anchor, Api};
use core::sync::atomic::{AtomicU32, Ordering};

unsafe fn write_anchor(grid: u32, out: *mut Anchor) -> bool {
    let Some((button, x, y)) = native::s541_anchor(grid) else { return false; };
    out.write(Anchor { button, x, y });
    true
}

unsafe fn read_cached_region(out: *mut [u8; 5184], x: u32, y: u32) -> bool {
    fw_api::s541_cached_region(&mut *out, x, y)
}

macro_rules! bind_services {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty = $path:path;)*) => {
        $(unsafe extern "C" fn $name($($arg: $ty),*) -> $ret { $path($($arg),*) })*
        static API: Api = Api { revision: abi::REVISION, $($name,)* };
    };
}
abi::s541_services!(bind_services);

pub(crate) const PLUGIN_ID: &[u8] = b"s541launcher";
static STOP_REQUEST: AtomicU32 = AtomicU32::new(0);

pub(crate) unsafe fn attach(callback: crate::plugin_abi::FeatureCallback) {
    callback((&API as *const Api).cast(), abi::GET_ENABLED);
}

pub(crate) fn request_stop(callback: u32) {
    STOP_REQUEST.store(callback, Ordering::Release);
}

pub(crate) unsafe fn tick() {
    let stop = STOP_REQUEST.swap(0, Ordering::AcqRel);
    if stop != 0 {
        let callback: crate::plugin_abi::FeatureCallback = core::mem::transmute(stop as usize);
        callback((&API as *const Api).cast(), abi::STOP);
    }
    if let Some(callback) = crate::plugin_native::feature(PLUGIN_ID) {
        callback((&API as *const Api).cast(), abi::TICK);
    }
}

pub(crate) unsafe fn pending() -> bool {
    STOP_REQUEST.load(Ordering::Acquire) != 0 || crate::plugin_native::feature(PLUGIN_ID)
        .is_some_and(|callback| callback((&API as *const Api).cast(), abi::PENDING) != 0)
}
