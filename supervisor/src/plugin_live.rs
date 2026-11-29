//! Loads committed, verified first-party modules off the UI and transport threads.
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU8, Ordering};

use sha2::{Digest, Sha256};

use crate::{fw_api, plugin_abi, plugin_host::PLUGIN_MAX, plugin_loader, plugin_native, plugin_store};

const IDLE: u8 = 0;
const QUEUED: u8 = 1;
const WORKING: u8 = 2;
const PROBING: u8 = 3;
const READY: u8 = 4;
const RESTART: u8 = 5;
const FAILED: u8 = 6;
const OUTDATED: u8 = 7;

const READ: u32 = 1;
const WRITE: u32 = 2;
const APPEND: u32 = 4;
const CREATE: u32 = 8;
const TRUNCATE: u32 = 16;
const SNAPSHOT: &[u8] = b"/data/.chaos-native-live.ko\0";

struct OfficialModule {
    id: &'static [u8],
    version: &'static [u8],
    size: usize,
    digest: [u8; 32],
}

const fn hex_digest(text: &[u8; 64]) -> [u8; 32] {
    const fn nibble(c: u8) -> u8 {
        if c <= b'9' { c - b'0' } else { c - b'a' + 10 }
    }
    let mut digest = [0; 32];
    let mut i = 0;
    while i < digest.len() {
        digest[i] = (nibble(text[2 * i]) << 4) | nibble(text[2 * i + 1]);
        i += 1;
    }
    digest
}

// ELF payloads of the first-party releases bundled in Chaos Sync for .043.
const OFFICIAL: &[OfficialModule] = &[
    OfficialModule { id: b"blur-buffers", version: b"1.0.0", size: 2532, digest: hex_digest(b"a4383d9802df75779978553d78ff6a42daa3df346fef4ad4eb920c93eb4a082a") },
    OfficialModule { id: b"cc-atlas", version: b"1.0.0", size: 2528, digest: hex_digest(b"4f4f1f403ffb7b12cf5c18fddbabcb4522d3fde1874bc5ff4fa4ede716cd98c5") },
    OfficialModule { id: b"floatingball", version: b"1.0.0", size: 210096, digest: hex_digest(b"655f74c63b601453b42eb0859cc46bc34babb203cc97290765f73bdff5d309e9") },
    OfficialModule { id: b"s541launcher", version: b"1.0.1", size: 129216, digest: hex_digest(b"a179c3f631674c50cea54a13b60241b721560917e8566fd1afa00ca6730d7b6f") },
    OfficialModule { id: b"connect-log", version: b"1.0.0", size: 2540, digest: hex_digest(b"cac08cfd28bf242a7777a18e29a8d4061715a668ce77e371e4717ba322eba473") },
    OfficialModule { id: b"font-hot", version: b"1.0.0", size: 2532, digest: hex_digest(b"2cf3675ec1db1784422b8db6bfaf55abd7362e8100a3602b02d96457fd73d1b0") },
    OfficialModule { id: b"file-manager", version: b"1.0.0", size: 2536, digest: hex_digest(b"b82d00d0871bedcf37e94d8751fe5ca97ea25e6bd2048232c52c6e537f001b27") },
    OfficialModule { id: b"icon-animation", version: b"1.0.0", size: 2540, digest: hex_digest(b"51cda9d3cfa05f022dbacfe6de9d4fb31f820562e20545202d8236c945eb38f3") },
    OfficialModule { id: b"app-manager", version: b"1.0.0", size: 2536, digest: hex_digest(b"6b7f5fda0e80b91ff0d43f70f3b65d419600e4d453c0a4deadec8578db9e20ab") },
    OfficialModule { id: b"nsh-terminal", version: b"1.0.0", size: 2536, digest: hex_digest(b"b885686c67742a0abb42037d10f4cd224143e9a659481367f3a15d11b239e1d6") },
    OfficialModule { id: b"bluetooth-pan", version: b"1.0.0", size: 2540, digest: hex_digest(b"53e29fc09ba7baf35423f9594057a10bddb4cedb40da36c0ac5ae14747d44be7") },
];

static JOB: [AtomicU8; PLUGIN_MAX] = [const { AtomicU8::new(IDLE) }; PLUGIN_MAX];
static EXPECTED: [AtomicU8; PLUGIN_MAX] = [const { AtomicU8::new(0) }; PLUGIN_MAX];
static WORKER: AtomicI32 = AtomicI32::new(0);
static WORKER_EXITED: AtomicBool = AtomicBool::new(false);
static MOUNTED: AtomicU32 = AtomicU32::new(0);

extern "C" {
    fn chaos_native_fs_lock() -> i32;
    fn chaos_native_fs_unlock();
    fn cc_io_open(path: *const u8, flags: u32) -> i32;
    fn cc_io_read(fd: i32, out: *mut u8, size: u32) -> i32;
    fn cc_io_write(fd: i32, bytes: *const u8, size: u32) -> i32;
    fn cc_io_seek(fd: i32, offset: i64, whence: i32) -> i64;
    fn cc_io_sync(fd: i32) -> i32;
    fn cc_io_close(fd: i32) -> i32;
    fn cc_io_remove(path: *const u8) -> i32;
}

fn official_index(id: &[u8]) -> Option<usize> {
    OFFICIAL.iter().position(|module| module.id == id)
}

pub(crate) fn is_official(id: &[u8]) -> bool { official_index(id).is_some() }

pub(crate) fn set_mounted(id: &[u8], mounted: bool) {
    if let Some(index) = official_index(id) {
        let mask = 1 << index;
        if mounted { MOUNTED.fetch_or(mask, Ordering::Release); }
        else { MOUNTED.fetch_and(!mask, Ordering::Release); }
    }
}

#[no_mangle]
pub unsafe extern "C" fn chaos_native_live_queue(directory: u32, id: *const u8, len: u32) -> u32 {
    if !(1..=PLUGIN_MAX as u32).contains(&directory) || id.is_null() || !(1..=32).contains(&len) {
        return 0;
    }
    let Some(index) = official_index(core::slice::from_raw_parts(id, len as usize)) else { return 0; };
    let slot = directory as usize - 1;
    let job = &JOB[slot];
    if job.load(Ordering::Acquire) != PROBING || plugin_native::retiring(slot) {
        EXPECTED[slot].store(index as u8, Ordering::Relaxed);
        job.store(QUEUED, Ordering::Release);
    }
    1
}

#[no_mangle]
pub extern "C" fn chaos_native_live_status(directory: u32) -> u32 {
    if !(1..=PLUGIN_MAX as u32).contains(&directory) { return 0; }
    let slot = directory as usize - 1;
    if plugin_native::retiring(slot) { return 1; }
    match JOB[slot].load(Ordering::Acquire) {
        QUEUED | WORKING | PROBING => 1,
        RESTART => 3,
        FAILED => 4,
        OUTDATED => 5,
        _ if plugin_native::is_ready(slot) => 2,
        _ => 0,
    }
}

pub(crate) fn probing_mask() -> u32 {
    JOB.iter().enumerate().fold(0, |mask, (slot, job)| {
        if job.load(Ordering::Acquire) == PROBING { mask | (1 << slot) } else { mask }
    })
}

pub(crate) fn writing_snapshot(slot: usize) -> bool {
    matches!(JOB[slot].load(Ordering::Acquire), QUEUED | WORKING)
}

pub(crate) fn pending() -> bool {
    WORKER.load(Ordering::Acquire) > 0 || JOB.iter().any(|job| {
        matches!(job.load(Ordering::Acquire), QUEUED | WORKING | PROBING)
    })
}

pub(crate) fn probed(slot: usize, ready: bool) {
    let result = if ready { READY } else { FAILED };
    if JOB[slot].compare_exchange(PROBING, result, Ordering::AcqRel, Ordering::Acquire).is_ok() {
        unsafe {
            if chaos_native_fs_lock() != 0 {
                let mut log = [0u8; 96];
                if plugin_store::slot_file(slot, b"insmod.log", &mut log) != 0 {
                    append_log(&log, if ready { b"live=ready\n" } else { b"live=registration-failed\n" });
                }
                chaos_native_fs_unlock();
            }
        }
    }
}

unsafe fn write_all(fd: i32, mut bytes: &[u8]) -> bool {
    while !bytes.is_empty() {
        let wrote = cc_io_write(fd, bytes.as_ptr(), bytes.len() as u32);
        if wrote <= 0 || wrote as usize > bytes.len() { return false; }
        bytes = &bytes[wrote as usize..];
    }
    true
}

unsafe fn append_log(path: &[u8], message: &[u8]) {
    let fd = cc_io_open(path.as_ptr(), WRITE | CREATE | APPEND);
    if fd >= 0 {
        if cc_io_seek(fd, 0, 2) >= 0 { let _ = write_all(fd, message); }
        let _ = cc_io_close(fd);
    }
}

unsafe fn stream_snapshot(source: i32, target: i32, module: &OfficialModule) -> u8 {
    let mut digest = Sha256::new();
    let mut block = [0u8; 2048];
    let mut remaining = module.size;
    while remaining != 0 {
        let cap = remaining.min(block.len());
        let got = cc_io_read(source, block.as_mut_ptr(), cap as u32);
        if got < 0 || got as usize > cap { return FAILED; }
        if got == 0 { return OUTDATED; }
        let data = &block[..got as usize];
        digest.update(data);
        if !write_all(target, data) { return FAILED; }
        remaining -= data.len();
    }
    let trailing = cc_io_read(source, block.as_mut_ptr(), 1);
    if trailing < 0 { return FAILED; }
    if trailing != 0 || *digest.finalize() != module.digest { return OUTDATED; }
    if cc_io_sync(target) < 0 { return FAILED; }
    PROBING
}

unsafe fn stage_verified_module(slot: usize, module: &OfficialModule) -> u8 {
    let mut source_path = [0u8; 96];
    if plugin_store::slot_file(slot, b"plugin.ko", &mut source_path) == 0 { return FAILED; }
    let source = cc_io_open(source_path.as_ptr(), READ);
    if source < 0 { return FAILED; }
    let target = cc_io_open(SNAPSHOT.as_ptr(), WRITE | CREATE | TRUNCATE);
    if target < 0 {
        let _ = cc_io_close(source);
        return FAILED;
    }
    let status = stream_snapshot(source, target, module);
    let source_close = cc_io_close(source);
    let target_close = cc_io_close(target);
    if source_close < 0 || target_close < 0 { FAILED } else { status }
}

unsafe fn load(slot: usize) -> u8 {
    if plugin_native::needs_restart(slot) { return RESTART; }
    if plugin_native::disabled_on_disk(slot) { return IDLE; }

    let mut manifest = [0u8; 512];
    let Some(text) = plugin_native::native_manifest(slot, &mut manifest) else { return FAILED; };
    let index = EXPECTED[slot].load(Ordering::Relaxed) as usize;
    let module = &OFFICIAL[index];
    if plugin_loader::value_of(text, b"id") != Some(module.id) { return OUTDATED; }
    if plugin_loader::value_of(text, b"entry") != Some(b"plugin.ko") { return OUTDATED; }
    let requested_version = plugin_loader::value_of(text, b"version");

    let mut node = [0u8; plugin_abi::MAX_DEV_PATH];
    if !plugin_abi::named_dev_path(module.id, &mut node) { return FAILED; }
    let resident = plugin_native::read_status(&node);
    if let Some(ref resident) = resident {
        if !plugin_native::matches_named_device(resident) { return RESTART; }
        if requested_version.is_none_or(|version| version == plugin_native::version(resident)) {
            return if resident.state == plugin_abi::state::READY && resident.fault == 0 { PROBING } else { RESTART };
        }
        // Retire a previous release only after the UI has stopped its callbacks
        // and the installed replacement has an approved version and digest.
        if MOUNTED.load(Ordering::Acquire) & (1 << index) != 0 { return FAILED; }
    }

    let mut log = [0u8; 96];
    if plugin_store::slot_file(slot, b"insmod.log", &mut log) == 0 { return FAILED; }
    let verified = if requested_version.is_some_and(|version| version != module.version) {
        OUTDATED
    } else {
        stage_verified_module(slot, module)
    };
    if verified != PROBING {
        let _ = cc_io_remove(SNAPSHOT.as_ptr());
        append_log(&log, if verified == OUTDATED { b"live=package-not-approved\n" } else { b"live=stage-failed\n" });
        return verified;
    }

    if resident.is_some() {
        let unregister: unsafe extern "C" fn(*const u8) -> i32 =
            core::mem::transmute(crate::firmware_target::SYM_UNREGISTER_DRIVER as usize);
        if unregister(node.as_ptr()) != 0 {
            let _ = cc_io_remove(SNAPSHOT.as_ptr());
            append_log(&log, b"live=node-retire-failed\n");
            return FAILED;
        }
    }

    let mut name = *b"cl000000\0";
    let hex = b"0123456789abcdef";
    for (i, &byte) in module.digest[..3].iter().enumerate() {
        name[2 + 2 * i] = hex[(byte >> 4) as usize];
        name[3 + 2 * i] = hex[(byte & 15) as usize];
    }
    let insmod: unsafe extern "C" fn(*const u8, *const u8) -> *mut core::ffi::c_void =
        core::mem::transmute(crate::firmware_target::SYM_INSMOD as usize);
    let handle = insmod(SNAPSHOT.as_ptr(), name.as_ptr());
    let _ = cc_io_remove(SNAPSHOT.as_ptr());
    append_log(&log, if handle.is_null() { b"live=insmod-failed\n" } else { b"live=insmod-ok\n" });
    if handle.is_null() { FAILED } else { PROBING }
}

#[no_mangle]
unsafe extern "C" fn chaos_native_load_worker(_argc: i32, _argv: *mut *mut u8) -> i32 {
    for (slot, job) in JOB.iter().enumerate() {
        if job.load(Ordering::Acquire) != QUEUED { continue; }
        if chaos_native_fs_lock() == 0 { break; }
        if plugin_native::retirement_pending() {
            chaos_native_fs_unlock();
            break;
        }
        if job.compare_exchange(QUEUED, WORKING, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            job.store(load(slot), Ordering::Release);
        }
        chaos_native_fs_unlock();
    }
    WORKER_EXITED.store(true, Ordering::Release);
    0
}

/// The existing UI timer owns task creation and reaping, while the task does
/// the file and kernel work. Bluetooth dispatch only publishes queue entries.
pub(crate) unsafe fn tick() {
    let pid = WORKER.load(Ordering::Acquire);
    if pid > 0 {
        let mut status = 0;
        let waited = fw_api::nsh_waitpid_nohang(pid, &mut status);
        if waited != pid && !(waited == -10 && WORKER_EXITED.load(Ordering::Acquire)) { return; }
        WORKER.store(0, Ordering::Release);
    }
    if !JOB.iter().any(|job| job.load(Ordering::Acquire) == QUEUED) { return; }
    WORKER_EXITED.store(false, Ordering::Release);
    let pid = fw_api::nsh_spawn(b"chaos.plugin.load\0".as_ptr(), chaos_native_load_worker, core::ptr::null_mut());
    if pid > 0 {
        WORKER.store(pid, Ordering::Release);
    } else {
        for job in &JOB {
            let _ = job.compare_exchange(QUEUED, FAILED, Ordering::AcqRel, Ordering::Acquire);
        }
    }
}
