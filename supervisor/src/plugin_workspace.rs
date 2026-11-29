//! Storage exported by official native plugins. The UI owner attaches and
//! detaches providers. Published memory stays resident until the watch reboots.
use core::ptr::NonNull;
use core::sync::atomic::{AtomicPtr, AtomicU32, Ordering};

pub(crate) struct Provider<T> {
    id: &'static [u8],
    abi: u32,
    callback: AtomicU32,
    pointer: AtomicPtr<T>,
}

impl<T> Provider<T> {
    pub(crate) const fn new(id: &'static [u8], abi: u32) -> Self {
        Self {
            id,
            abi,
            callback: AtomicU32::new(0),
            pointer: AtomicPtr::new(core::ptr::null_mut()),
        }
    }

    pub(crate) fn get(&self) -> Option<NonNull<T>> {
        NonNull::new(self.pointer.load(Ordering::Acquire))
    }

    /// The callback provides initialized storage for the agreed layout. Return
    /// the previous pointer when a provider changes so owners can clean up.
    pub(crate) unsafe fn sync(&self) -> Option<Option<NonNull<T>>> {
        let feature = crate::plugin_native::feature(self.id);
        let address = feature.map_or(0, |callback| callback as u32);
        if self.callback.swap(address, Ordering::Relaxed) == address {
            return None;
        }
        let size = core::mem::size_of::<T>() as u32;
        let request = [self.abi, size];
        let pointer = feature.map_or(0, |callback| callback(request.as_ptr().cast(), 1));
        let end = pointer.checked_add(size.saturating_sub(1) & !3);
        let valid = pointer % core::mem::align_of::<T>() as u32 == 0
            && crate::mem::safe_ptr(pointer)
            && end.is_some_and(|last| crate::mem::safe_ptr(last));
        let next = if valid {
            pointer as *mut T
        } else {
            core::ptr::null_mut()
        };
        let old = self.pointer.swap(next, Ordering::AcqRel);
        (old != next).then(|| NonNull::new(old))
    }
}
