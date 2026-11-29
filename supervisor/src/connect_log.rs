//! ChaosConnect-only INFO records, RAM only; all access is on the UI/owner loop.
use crate::connect_log_buffer::Records;
use crate::text::W;
use core::sync::atomic::{AtomicU32, Ordering};

pub(crate) const VIEW_BYTES: usize = 16 * 1024;
pub(crate) const TEXT_BYTES: usize = 16 * 1024;
pub(crate) const LINE_COUNT: usize = 1024;

#[repr(C)]
pub(crate) struct Workspace {
    records: Records<{32 * 1024}>,
    pub view: [u8; VIEW_BYTES],
    pub text: [u8; TEXT_BYTES],
    pub offsets: [u32; LINE_COUNT],
}

#[cfg(target_pointer_width = "32")]
const _: () = assert!(core::mem::size_of::<Workspace>() == 69_640);

static WORKSPACE: AtomicU32 = AtomicU32::new(0);
static mut CALLBACK: u32 = 0;

pub(crate) fn workspace() -> Option<core::ptr::NonNull<Workspace>> {
    core::ptr::NonNull::new(WORKSPACE.load(Ordering::Acquire) as *mut Workspace)
}

pub(crate) unsafe fn sync_provider() {
    let feature = crate::plugin_native::feature(b"connect-log");
    let address = feature.map_or(0, |callback| callback as u32);
    if CALLBACK == address { return; }
    CALLBACK = address;
    let pointer = feature.map_or(0, |callback| {
        let layout = [0x434C_0001u32, core::mem::size_of::<Workspace>() as u32];
        callback(layout.as_ptr().cast(), 1)
    });
    let pointer = if pointer != 0 && crate::mem::safe_ptr(pointer) { pointer } else { 0 };
    if WORKSPACE.swap(pointer, Ordering::AcqRel) != pointer {
        for page in [crate::page::Pid::Connect, crate::page::Pid::ConnectLog] {
            if crate::page_is_live(page as usize) { crate::render_req(page as u32); }
        }
    }
}

fn pad(w: &mut W, value: i32) {
    let n = value.clamp(0, 99) as u8;
    unsafe { w.c(b'0' + n / 10).c(b'0' + n % 10); }
}

pub(crate) unsafe fn line(message: &str) { append(message.as_bytes()); }

unsafe fn append(message: &[u8]) {
    let Some(workspace) = workspace() else { return; };
    let mut bytes = [0u8; 1024];
    let mut w = W::new(bytes.as_mut_ptr(), bytes.len());
    w.c(b'[');
    if let Some(tm) = crate::time_set::now_tm() {
        pad(&mut w, tm[2]); w.c(b':'); pad(&mut w, tm[1]); w.c(b':'); pad(&mut w, tm[0]);
    } else { w.s(b"??:??:??"); }
    w.s(b"] INFO ");
    // Escape controls and invalid filename bytes; a filename cannot forge log rows.
    let mut rest = message;
    while !rest.is_empty() && w.len() + 5 < bytes.len() {
        let valid = match core::str::from_utf8(rest) { Ok(s) => s.len(), Err(e) => e.valid_up_to() };
        if valid == 0 {
            const HEX: &[u8] = b"0123456789abcdef";
            let b = rest[0]; w.s(b"\\x").c(HEX[(b >> 4) as usize]).c(HEX[(b & 15) as usize]);
            rest = &rest[1..]; continue;
        }
        for ch in core::str::from_utf8_unchecked(&rest[..valid]).chars() {
            if w.len() + 5 >= bytes.len() { break; }
            if ch.is_control() { w.c(b' '); }
            else { let mut tmp = [0; 4]; w.s(ch.encode_utf8(&mut tmp).as_bytes()); }
        }
        rest = &rest[valid..];
    }
    w.end();
    (*workspace.as_ptr()).records.push(&bytes[..w.len()]);
}

/// File engine callbacks run on the owner loop, never on Bluetooth RX/TX threads.
#[no_mangle]
pub unsafe extern "C" fn chaos_connect_log(message: *const u8) {
    if message.is_null() { return; }
    let mut n = 0;
    while n < 900 && *message.add(n) != 0 { n += 1; }
    append(core::slice::from_raw_parts(message, n));
}

pub(crate) unsafe fn clear() {
    if let Some(workspace) = workspace() { (*workspace.as_ptr()).records.clear(); }
}

pub(crate) unsafe fn page(workspace: *mut Workspace, skip: usize, limit: usize) -> (usize, usize) {
    let view = &mut (*workspace).view;
    (*workspace).records.page(&mut view[..VIEW_BYTES - 1], skip, limit)
}
