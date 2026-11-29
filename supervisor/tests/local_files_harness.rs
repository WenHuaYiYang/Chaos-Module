//! Production local controller + production C filesystem adapter seams on real POSIX files.
#![allow(dead_code, static_mut_refs)]
use std::path::PathBuf;
mod keyboard {
    pub enum Completion {
        FileName,
    }
    pub unsafe fn open(_: *const u8, _: Completion) {}
}
mod page {
    pub enum Pid {
        Files = 50,
        FileDetail = 51,
    }
}
pub fn render_req(_: u32) {}
pub struct W {
    p: *mut u8,
    cap: usize,
    n: usize,
}
impl W {
    pub fn new(p: *mut u8, cap: usize) -> Self {
        Self { p, cap, n: 0 }
    }
    pub unsafe fn c(&mut self, c: u8) -> &mut Self {
        if self.n + 1 < self.cap {
            *self.p.add(self.n) = c;
            self.n += 1;
        }
        self
    }
    pub unsafe fn s(&mut self, s: &[u8]) -> &mut Self {
        for &c in s {
            self.c(c);
        }
        self
    }
    pub unsafe fn n(&mut self, n: u32) -> &mut Self {
        self.s(n.to_string().as_bytes())
    }
    pub unsafe fn end(&mut self) {
        *self.p.add(self.n) = 0;
    }
}
#[path = "../src/file_manager.rs"]
mod manager;
unsafe extern "C" {
    fn cc_test_root(root: *const std::ffi::c_char);
}
fn main() {
    unsafe {
        let mut workspace = manager::workspace().unwrap();
        let state = workspace.as_mut();
        let root = PathBuf::from(std::env::var_os("CHAOS_CONNECT_TEST_ROOT").unwrap());
        let c_root = std::ffi::CString::new(root.to_str().unwrap()).unwrap();
        cc_test_root(c_root.as_ptr());
        std::fs::create_dir_all(root.join("data")).unwrap();
        for i in 0..19 {
            std::fs::write(root.join(format!("data/item{i}.txt")), format!("hello-{i}")).unwrap();
        }
        state.load();
        assert_eq!((state.total, state.count), (19, 8));
        let mut seen = std::collections::BTreeSet::new();
        for page in 0..3 {
            state.offset = page * 8;
            state.load();
            for e in &state.entries[..state.count] {
                seen.insert(e.name);
            }
        }
        assert_eq!(seen.len(), 19);
        state.offset = 999;
        state.load();
        assert_eq!(state.offset, 16);
        // The MinGW fixture uses narrow CRT filenames. Rust path tests still
        // exercise UTF-8 names on Windows; POSIX tests use UTF-8 end to end.
        let name = if cfg!(windows) { "new-folder" } else { "新目录" };
        let c_name = std::ffi::CString::new(name).unwrap();
        let child = root.join("data").join(name);
        state.mkdir();
        assert!(state.save_name(c_name.as_ptr().cast()));
        assert!(child.is_dir());
        state.mkdir();
        assert!(!state.save_name(b"../escape\0".as_ptr()));
        assert!(!state.save_name(c_name.as_ptr().cast()));
        state.dir = manager::path::join(b"/data", name.as_bytes()).unwrap();
        state.load();
        assert_eq!(state.count, 0);
        state.current();
        assert!(state.remove());
        assert!(!child.exists());
        state.dir = [0; 256];
        state.dir[..6].copy_from_slice(b"/data\0");
        state.offset = 0;
        state.load();
        let i = state.entries[..state.count]
            .iter()
            .position(|e| !e.directory)
            .unwrap();
        assert!(state.select(i));
        state.preview();
        let s = std::ffi::CStr::from_ptr(state.preview.as_ptr().cast())
            .to_str()
            .unwrap();
        assert!(s.contains("hello-"));
        state.rename();
        assert!(state.save_name(b"renamed.txt\0".as_ptr()));
        assert!(root.join("data/renamed.txt").is_file());
        assert!(state.remove());
        assert!(!root.join("data/renamed.txt").exists());
        state.current();
        assert!(!state.remove()); // /data is nonempty: never recursive
        state.up();
        assert_eq!(&state.dir[..2], b"/\0");
        state.current();
        assert!(!state.remove());
        std::fs::write(root.join("data/binary"), [0xff, 0x80, 1, 2]).unwrap();
        state.target = [0; 256];
        state.target[..13].copy_from_slice(b"/data/binary\0");
        state.info.directory = 0;
        state.info.size = 4;
        state.preview();
        assert!(std::ffi::CStr::from_ptr(state.preview.as_ptr().cast())
            .to_str()
            .unwrap()
            .contains("FF 80"));
        std::fs::write(root.join("data/chinese"), "字".repeat(1000)).unwrap();
        state.target = [0; 256];
        state.target[..14].copy_from_slice(b"/data/chinese\0");
        state.info.size = 3000;
        state.preview();
        let preview = std::ffi::CStr::from_ptr(state.preview.as_ptr().cast())
            .to_str()
            .unwrap();
        assert!(preview.contains("字") && !preview.contains("十六进制"));
        state.target = [0; 256];
        state.target[..10].copy_from_slice(b"/dev/tty0\0");
        state.preview();
        assert_eq!(state.preview[0], 0);
        println!("PASS local files: paging, mkdir, traversal/conflict rejection, UTF-8 preview, rename, delete, nonrecursive directories, root/device protection");
    }
}
