//! Local filesystem controller using the already verified .043 C VFS adapter.
use crate::keyboard;
#[path = "file_path.rs"]
pub(crate) mod path;
const CAP: usize = path::CAP;
pub(crate) const PAGE_SIZE: usize = 8;
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Stat {
    pub size: u32,
    pub directory: u8,
    pad: [u8; 3],
    pub mtime: u32,
}
impl Stat {
    const EMPTY: Self = Self {
        size: 0,
        directory: 0,
        pad: [0; 3],
        mtime: 0,
    };
}
#[repr(C)]
struct Dirent {
    name: [u8; 256],
    directory: u8,
}
extern "C" {
    fn cc_io_opendir(path: *const u8) -> *mut u8;
    fn cc_io_readdir(dir: *mut u8, out: *mut Dirent) -> i32;
    fn cc_io_closedir(dir: *mut u8) -> i32;
    fn cc_io_stat(path: *const u8, out: *mut Stat) -> i32;
    fn cc_io_mkdir(path: *const u8) -> i32;
    fn cc_io_rename(a: *const u8, b: *const u8) -> i32;
    fn cc_io_remove(path: *const u8) -> i32;
    fn cc_io_rmdir(path: *const u8) -> i32;
    fn cc_io_open(path: *const u8, flags: u32) -> i32;
    fn cc_io_read(fd: i32, out: *mut u8, n: u32) -> i32;
    fn cc_io_close(fd: i32) -> i32;
}
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Entry {
    pub name: [u8; CAP],
    pub directory: bool,
}
impl Entry {
    const EMPTY: Self = Self {
        name: [0; CAP],
        directory: false,
    };
}
#[repr(C)]
pub(crate) struct Workspace {
    pub(crate) dir: [u8; CAP],
    pub(crate) target: [u8; CAP],
    pub(crate) entries: [Entry; PAGE_SIZE],
    pub(crate) count: usize,
    pub(crate) total: usize,
    pub(crate) offset: usize,
    pub(crate) info: Stat,
    pub(crate) message: [u8; 96],
    pub(crate) preview: [u8; 8192],
    pub(crate) preview_rows: u32,
    edit: u8,
    pub(crate) labels: [[u8; 280]; PAGE_SIZE],
    pub(crate) meta: [u8; 768],
    pub(crate) show_preview: bool,
    pub(crate) delete_pending: bool,
}

#[cfg(target_arch = "arm")]
const _: () = assert!(core::mem::size_of::<Workspace>() == 13_896);
#[cfg(target_arch = "arm")]
static PROVIDER: crate::plugin_workspace::Provider<Workspace> =
    crate::plugin_workspace::Provider::new(b"file-manager", 0x464D_0001);
#[cfg(not(target_arch = "arm"))]
static mut HOST_WORKSPACE: Workspace = Workspace {
    dir: [0; CAP],
    target: [0; CAP],
    entries: [Entry::EMPTY; PAGE_SIZE],
    count: 0,
    total: 0,
    offset: 0,
    info: Stat::EMPTY,
    message: [0; 96],
    preview: [0; 8192],
    preview_rows: 0,
    edit: 0,
    labels: [[0; 280]; PAGE_SIZE],
    meta: [0; 768],
    show_preview: false,
    delete_pending: false,
};

pub(crate) fn workspace() -> Option<core::ptr::NonNull<Workspace>> {
    #[cfg(target_arch = "arm")]
    {
        PROVIDER.get()
    }
    #[cfg(not(target_arch = "arm"))]
    {
        core::ptr::NonNull::new(core::ptr::addr_of_mut!(HOST_WORKSPACE))
    }
}

#[cfg(target_arch = "arm")]
pub(crate) unsafe fn sync_provider() {
    let Some(old) = PROVIDER.sync() else {
        return;
    };
    let current = workspace();
    let home = crate::page::Pid::Home as usize;
    if old.is_some() != current.is_some() && crate::page_is_live(home) {
        crate::render_req(home as u32);
    }
    if let Some(old) = old {
        (*old.as_ptr()).edit = 0;
        (*old.as_ptr()).delete_pending = false;
        (*old.as_ptr()).show_preview = false;
    }
    let files = crate::page::Pid::Files as usize;
    if crate::page_is_live(files) {
        if let Some(new) = current {
            (*new.as_ptr()).load();
        }
        crate::render_req(files as u32);
    }
    let detail = crate::page::Pid::FileDetail as usize;
    if crate::page_is_live(detail) {
        crate::render_req(detail as u32);
    }
}

/// Keyboard completion can arrive after the plugin has been disabled.
pub(crate) unsafe fn save_name(value: *const u8) -> bool {
    workspace().is_some_and(|mut state| state.as_mut().save_name(value))
}

pub(crate) unsafe fn completion_message() -> *const u8 {
    workspace().map_or("文件管理器已停用\0".as_ptr(), |state| {
        core::ptr::addr_of!((*state.as_ptr()).message).cast()
    })
}

impl Workspace {
    unsafe fn message(&mut self, text: &str, rc: i32) {
        let mut w = crate::W::new(core::ptr::addr_of_mut!(self.message).cast(), 96);
        w.s(text.as_bytes());
        if rc < 0 {
            w.s(b" errno=").n(rc.unsigned_abs());
        }
        w.end();
    }
    pub(crate) unsafe fn load(&mut self) {
        if self.dir[0] == 0 {
            self.dir[..6].copy_from_slice(b"/data\0");
        }
        self.count = 0;
        self.total = 0;
        self.entries = [Entry::EMPTY; PAGE_SIZE];
        let d = cc_io_opendir(self.dir.as_ptr());
        if d.is_null() {
            self.message("无法打开目录", 0);
            return;
        }
        loop {
            let mut e = Dirent {
                name: [0; CAP],
                directory: 0,
            };
            let rc = cc_io_readdir(d, &mut e);
            if rc != 0 {
                if rc < 0 {
                    self.message("读取目录失败", rc);
                }
                break;
            }
            let n = path::len(&e.name);
            if n == 0 || &e.name[..n] == b"." || &e.name[..n] == b".." {
                continue;
            }
            if self.total >= self.offset && self.count < PAGE_SIZE {
                self.entries[self.count] = Entry {
                    name: e.name,
                    directory: e.directory != 0,
                };
                self.count += 1;
            }
            self.total += 1;
        }
        cc_io_closedir(d);
        if self.offset >= self.total && self.offset != 0 {
            self.offset = self.total.saturating_sub(1) / PAGE_SIZE * PAGE_SIZE;
            self.load();
        }
    }
    pub(crate) unsafe fn up(&mut self) {
        self.dir = path::parent(&self.dir);
        self.offset = 0;
        self.message[0] = 0;
        self.load();
    }
    pub(crate) unsafe fn select(&mut self, i: usize) -> bool {
        if i >= self.count {
            return false;
        }
        let Some(p) = path::join(&self.dir, &self.entries[i].name) else {
            self.message("路径无效或过长", 0);
            return false;
        };
        self.target = p;
        self.info = Stat::EMPTY;
        let rc = cc_io_stat(self.target.as_ptr(), core::ptr::addr_of_mut!(self.info));
        if rc < 0 {
            self.message("文件信息读取失败", rc);
            return false;
        }
        if self.info.directory != 0 {
            self.dir = self.target;
            self.offset = 0;
            self.message[0] = 0;
            self.load();
            false
        } else {
            true
        }
    }
    pub(crate) unsafe fn current(&mut self) {
        self.target = self.dir;
        self.info = Stat::EMPTY;
        cc_io_stat(self.target.as_ptr(), core::ptr::addr_of_mut!(self.info));
    }
    pub(crate) unsafe fn mkdir(&mut self) {
        self.edit = 1;
        keyboard::open(core::ptr::null(), keyboard::Completion::FileName);
    }
    pub(crate) unsafe fn rename(&mut self) {
        self.edit = 2;
        let at = path::len(&self.target);
        let name = self.target[..at]
            .iter()
            .rposition(|&c| c == b'/')
            .map(|i| i + 1)
            .unwrap_or(0);
        keyboard::open(
            self.target.as_ptr().add(name),
            keyboard::Completion::FileName,
        );
    }
    pub(crate) unsafe fn save_name(&mut self, value: *const u8) -> bool {
        if self.edit == 0 {
            return false;
        }
        let mut n = 0;
        while n < 255 && *value.add(n) != 0 {
            n += 1;
        }
        let name = core::slice::from_raw_parts(value, n);
        let base = if self.edit == 1 {
            self.dir
        } else {
            path::parent(&self.target)
        };
        let Some(dest) = path::join(&base, name) else {
            self.message("名称无效或路径过长", 0);
            return false;
        };
        if path::blocked(&dest)
            || self.edit == 2 && (path::blocked(&self.target) || path::len(&self.target) == 1)
        {
            self.message("该路径不支持操作", 0);
            return false;
        }
        let mut existing = Stat::EMPTY;
        if cc_io_stat(dest.as_ptr(), &mut existing) == 0 {
            self.message("目标已存在", 0);
            return false;
        }
        let rc = if self.edit == 1 {
            cc_io_mkdir(dest.as_ptr())
        } else {
            cc_io_rename(self.target.as_ptr(), dest.as_ptr())
        };
        if rc < 0 {
            self.message("操作失败", rc);
            return false;
        }
        if self.edit == 2 {
            let old = self.target;
            self.target = dest;
            if self.dir == old {
                self.dir = dest;
            }
        }
        self.message("操作成功", 0);
        self.load();
        crate::render_req(crate::page::Pid::Files as u32);
        if self.edit == 2 {
            crate::render_req(crate::page::Pid::FileDetail as u32);
        }
        self.edit = 0;
        true
    }
    pub(crate) unsafe fn remove(&mut self) -> bool {
        if path::len(&self.target) <= 1 || path::blocked(&self.target) {
            self.message("该路径不支持删除", 0);
            return false;
        }
        let rc = if self.info.directory != 0 {
            cc_io_rmdir(self.target.as_ptr())
        } else {
            cc_io_remove(self.target.as_ptr())
        };
        if rc < 0 {
            self.message("删除失败（目录必须为空）", rc);
            return false;
        }
        if self.target == self.dir {
            self.dir = path::parent(&self.dir);
            self.offset = 0;
        }
        self.message("已删除", 0);
        self.load();
        true
    }
    pub(crate) unsafe fn preview(&mut self) {
        self.preview[0] = 0;
        self.preview_rows = 1;
        if self.info.directory != 0 || path::blocked(&self.target) {
            self.message("该路径不支持预览", 0);
            return;
        }
        let fd = cc_io_open(self.target.as_ptr(), 1);
        if fd < 0 {
            self.message("打开文件失败", fd);
            return;
        }
        let mut bytes = [0u8; 2048];
        let mut n = 0;
        while n < bytes.len() {
            let r = cc_io_read(fd, bytes.as_mut_ptr().add(n), (bytes.len() - n) as u32);
            if r <= 0 {
                if r < 0 {
                    self.message("读取文件失败", r);
                }
                break;
            }
            n += r as usize;
        }
        cc_io_close(fd);
        let mut w = crate::W::new(core::ptr::addr_of_mut!(self.preview).cast(), 8192);
        let mut width = 0;
        let text = match core::str::from_utf8(&bytes[..n]) {
            Ok(text) => Some(text),
            Err(e) if e.error_len().is_none() => {
                core::str::from_utf8(&bytes[..e.valid_up_to()]).ok()
            }
            _ => None,
        };
        if let Some(text) = text {
            for c in text.chars() {
                if c == '\n' {
                    w.c(b'\n');
                    self.preview_rows += 1;
                    width = 0;
                    continue;
                }
                let cost = if c.is_ascii() { 1 } else { 2 };
                if width + cost > 20 {
                    w.c(b'\n');
                    self.preview_rows += 1;
                    width = 0;
                }
                if c.is_control() {
                    w.c(b' ');
                } else {
                    let mut b = [0; 4];
                    w.s(c.encode_utf8(&mut b).as_bytes());
                }
                width += cost;
            }
        } else {
            w.s("二进制（十六进制）\n".as_bytes());
            self.preview_rows += 1;
            const HEX: &[u8] = b"0123456789ABCDEF";
            for (i, &b) in bytes[..n.min(256)].iter().enumerate() {
                w.c(HEX[(b >> 4) as usize])
                    .c(HEX[(b & 15) as usize])
                    .c(b' ');
                if i % 6 == 5 {
                    w.c(b'\n');
                    self.preview_rows += 1;
                }
            }
        }
        if self.info.size > n as u32 {
            w.s("\n（仅显示前2KiB）".as_bytes());
            self.preview_rows += 2;
        }
        w.end();
    }
}
