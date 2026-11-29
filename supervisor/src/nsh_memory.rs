//! The three sessions keep separate SPSC queues and share only their provider.
#[path = "nsh_queue.rs"]
pub(crate) mod queue;

use core::sync::atomic::{AtomicU32, Ordering};

#[repr(C)]
pub(crate) struct Channel {
    pub(crate) rx: queue::Spsc<8192>,
    pub(crate) tx: queue::Spsc<2048>,
}

#[repr(C)]
struct Workspace {
    channels: [Channel; 3],
    transcript: crate::terminal_ui::Transcript,
}

const _: () = assert!(core::mem::size_of::<Workspace>() == 39_680);
static PROVIDER: crate::plugin_workspace::Provider<Workspace> =
    crate::plugin_workspace::Provider::new(b"nsh-terminal", 0x4E53_0001);
static EPOCH: AtomicU32 = AtomicU32::new(0);

pub(crate) fn channel(index: usize) -> Option<&'static Channel> {
    let state = PROVIDER.get()?;
    unsafe { Some(&(*state.as_ptr()).channels[index]) }
}

pub(crate) fn transcript() -> Option<core::ptr::NonNull<crate::terminal_ui::Transcript>> {
    let state = PROVIDER.get()?;
    unsafe { core::ptr::NonNull::new(core::ptr::addr_of_mut!((*state.as_ptr()).transcript)) }
}

pub(crate) fn epoch() -> u32 {
    EPOCH.load(Ordering::Acquire)
}

pub(crate) unsafe fn sync_provider() {
    if PROVIDER.sync().is_some() {
        EPOCH.fetch_add(1, Ordering::AcqRel);
        crate::terminal_ui::provider_changed();
    }
}
