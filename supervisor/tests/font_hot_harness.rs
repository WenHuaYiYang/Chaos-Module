//! Optional font hot replacement and rollback against a fixed-address font manager.
#![allow(dead_code, static_mut_refs)]

use core::ptr;

macro_rules! st_rd {
    ($value:expr) => { ptr::read_volatile(ptr::addr_of!($value)) };
}
macro_rules! st_wr {
    ($place:expr, $value:expr) => { ptr::write_volatile(ptr::addr_of_mut!($place), $value) };
}

mod mem {
    pub unsafe fn rd32(p: *const u32) -> u32 { p.read_volatile() }
}

fn safe_ptr(address: u32) -> bool {
    address % 4 == 0 && (0x2010_0000..0x2012_0000).contains(&address)
}

fn plausible_ptr(address: u32) -> bool { safe_ptr(address) }

mod fw_api {
    pub fn screen_is_on() -> bool { true }
}

mod font_apply {
    pub fn quiet() -> bool { true }
    pub fn cch_n() -> u32 { 1 }
    pub fn cch_face_for_size(size: u32) -> u32 {
        assert_eq!(size, 24);
        super::CUSTOM_WRAPPER
    }
    pub fn ensure_face_for_size(_: u32) -> u32 { unreachable!() }
    pub fn hot_build_reset() {}
}

mod plugin_workspace {
    use core::ptr::NonNull;
    use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
    pub static ENABLED: AtomicBool = AtomicBool::new(false);

    pub struct Provider<T> { current: AtomicPtr<T> }
    impl<T> Provider<T> {
        pub const fn new(id: &[u8], abi: u32) -> Self {
            assert!(id.len() == 8 && abi == 0x4648_0001);
            Self { current: AtomicPtr::new(core::ptr::null_mut()) }
        }
        pub fn get(&self) -> Option<NonNull<T>> {
            NonNull::new(self.current.load(Ordering::Acquire))
        }
        pub unsafe fn sync(&self) -> Option<Option<NonNull<T>>> {
            match (ENABLED.load(Ordering::Acquire), self.get()) {
                (true, None) => {
                    let data = std::alloc::alloc_zeroed(std::alloc::Layout::new::<T>()).cast::<T>();
                    assert!(!data.is_null());
                    self.current.store(data, Ordering::Release);
                    Some(None)
                }
                (false, Some(old)) => {
                    self.current.store(core::ptr::null_mut(), Ordering::Release);
                    Some(Some(old))
                }
                _ => None,
            }
        }
    }
}

#[path = "../src/font_hot.rs"]
mod font_hot;

const BASE: usize = 0x2010_0000;
const MEMORY_BYTES: usize = 0x2_0000;
const MANAGER_SLOT: u32 = 0x2010_3174;
const FONT_MANAGER: u32 = 0x2010_8000;
const PATH_MANAGER: u32 = 0x2010_9000;
const STOCK_RECORD: u32 = 0x2010_A000;
const STOCK_FACE: u32 = 0x2010_B000;
const STOCK_WRAPPER: u32 = 0x2010_C000;
const CUSTOM_WRAPPER: u32 = 0x2010_D000;
const CUSTOM_RECORD: u32 = 0x2010_E000;
const CUSTOM_DESCRIPTOR: u32 = 0x2010_F000;

#[cfg(unix)]
unsafe extern "C" {
    fn mmap(address: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, offset: isize) -> *mut u8;
}
#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualAlloc(address: *mut u8, len: usize, flags: u32, access: u32) -> *mut u8;
}

unsafe fn map() {
    #[cfg(unix)]
    let address = mmap(BASE as *mut u8, MEMORY_BYTES, 3, 0x32, -1, 0);
    #[cfg(windows)]
    let address = VirtualAlloc(BASE as *mut u8, MEMORY_BYTES, 0x3000, 4);
    assert_eq!(address as usize, BASE);
}

unsafe fn put(address: u32, value: u32) { (address as *mut u32).write(value); }
unsafe fn bytes(address: u32, count: usize) -> &'static [u32] {
    core::slice::from_raw_parts(address as *const u32, count)
}
unsafe fn frames() { for _ in 0..20 { font_hot::tick(); } }

fn main() {
    use core::sync::atomic::Ordering;
    unsafe {
        map();
        put(MANAGER_SLOT, FONT_MANAGER);
        put(FONT_MANAGER + 0x1c, PATH_MANAGER);
        put(PATH_MANAGER, 48);
        put(PATH_MANAGER + 12, 40);
        put(PATH_MANAGER + 16, STOCK_WRAPPER);
        put(STOCK_RECORD, STOCK_FACE);
        put(STOCK_RECORD + 8, 24);
        put(STOCK_WRAPPER + 36, STOCK_RECORD);
        put(CUSTOM_WRAPPER + 36, CUSTOM_RECORD);
        put(CUSTOM_RECORD, CUSTOM_DESCRIPTOR + 4);
        put(CUSTOM_DESCRIPTOR, 0x5f5f_4654);
        let original = [1, 2, 3, 4, 5, 6, 7];
        let custom = [11, 12, 13, 14, 15, 16, CUSTOM_DESCRIPTOR];
        ptr::copy_nonoverlapping(original.as_ptr(), STOCK_FACE as *mut u32, 7);
        ptr::copy_nonoverlapping(original.as_ptr(), STOCK_WRAPPER as *mut u32, 7);
        ptr::copy_nonoverlapping(custom.as_ptr(), (CUSTOM_DESCRIPTOR + 4) as *mut u32, 7);

        frames();
        assert_eq!(bytes(STOCK_FACE, 7), original);
        plugin_workspace::ENABLED.store(true, Ordering::Release);
        font_hot::sync_provider();
        frames();
        assert_eq!(bytes(STOCK_FACE, 7), custom);
        assert_eq!(bytes(STOCK_WRAPPER, 7), custom);
        frames();

        put(MANAGER_SLOT, 0);
        plugin_workspace::ENABLED.store(false, Ordering::Release);
        font_hot::sync_provider();
        assert!(font_hot::restore_pending());
        frames();
        assert_eq!(bytes(STOCK_WRAPPER, 7), custom);
        put(MANAGER_SLOT, FONT_MANAGER);
        frames();
        assert!(!font_hot::restore_pending());
        assert_eq!(bytes(STOCK_FACE, 7), original);
        assert_eq!(bytes(STOCK_WRAPPER, 7), original);
        frames();
        assert_eq!(bytes(STOCK_WRAPPER, 7), original);
    }
    println!("PASS optional font hot replacement, deferred rollback, and original stock font restored");
}
