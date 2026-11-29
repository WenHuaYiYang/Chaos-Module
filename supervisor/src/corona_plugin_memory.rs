//! Changes buffer providers at the Corona UI owner boundary.
use crate::plugin_abi::FeatureCallback;

const BLUR_ID: &[u8] = b"blur-buffers";
const ATLAS_ID: &[u8] = b"cc-atlas";

extern "C" {
    fn chaos_corona_attach_blur(module: Option<FeatureCallback>);
    fn chaos_corona_attach_atlas(module: Option<FeatureCallback>);
}

static mut BLUR_CALLBACK: u32 = 0;
static mut ATLAS_CALLBACK: u32 = 0;

pub(crate) unsafe fn tick() {
    let blur = crate::plugin_native::feature(BLUR_ID);
    let blur_addr = blur.map_or(0, |callback| callback as u32);
    if BLUR_CALLBACK != blur_addr {
        chaos_corona_attach_blur(blur);
        BLUR_CALLBACK = blur_addr;
        crate::background_home::remount();
        for page in [crate::page::Pid::Beautify, crate::page::Pid::Blur] {
            if crate::page_is_live(page as usize) { crate::render_req(page as u32); }
        }
    }
    let atlas = crate::plugin_native::feature(ATLAS_ID);
    let atlas_addr = atlas.map_or(0, |callback| callback as u32);
    if ATLAS_CALLBACK != atlas_addr {
        chaos_corona_attach_atlas(atlas);
        ATLAS_CALLBACK = atlas_addr;
        let page = crate::page::Pid::BlurZone as u32;
        if crate::page_is_live(page as usize) { crate::render_req(page); }
    }
}
