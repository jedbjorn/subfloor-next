//! Memory for what opens the vault: pages of its own, kept out of swap and of
//! core dumps, and wiped before they go back.
use std::{
    ops::{Deref, DerefMut},
    ptr::NonNull,
    sync::atomic::{AtomicBool, Ordering},
};
use zeroize::Zeroize;

/// Whole pages from the kernel, zeroed.
pub(super) struct Pages {
    at: NonNull<u8>,
    len: usize,
}

// SAFETY: the pages belong to this value alone.
unsafe impl Send for Pages {}
// SAFETY: shared access only reads.
unsafe impl Sync for Pages {}

impl Pages {
    /// None when the kernel has no memory to give.
    pub(super) fn new(len: usize) -> Option<Self> {
        let len = len.max(1);
        // SAFETY: a new private mapping at an address the kernel chooses.
        let at = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if at == libc::MAP_FAILED {
            return None;
        }
        // SAFETY: the mapping made above.
        unsafe { libc::madvise(at, len, libc::MADV_DONTDUMP) };
        Some(Self {
            at: NonNull::new(at.cast())?,
            len,
        })
    }

    /// The same, never swapped out. Without the right to lock this much the
    /// pages are used as they are, and the log says so once.
    pub(super) fn locked(len: usize) -> Option<Self> {
        static SAID: AtomicBool = AtomicBool::new(false);
        let pages = Self::new(len)?;
        // SAFETY: a mapping of this process.
        if unsafe { libc::mlock(pages.at.as_ptr().cast(), pages.len) } != 0
            && !SAID.swap(true, Ordering::Relaxed)
        {
            eprintln!("Vault keys in memory could not be kept out of swap (locked memory limit).");
        }
        Some(pages)
    }

    pub(super) fn bytes(&self) -> &[u8] {
        // SAFETY: mapped and zeroed for as long as `self` lives.
        unsafe { std::slice::from_raw_parts(self.at.as_ptr(), self.len) }
    }

    pub(super) fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: as above, and borrowed mutably.
        unsafe { std::slice::from_raw_parts_mut(self.at.as_ptr(), self.len) }
    }

    pub(super) fn start(&self) -> *mut u8 {
        self.at.as_ptr()
    }
}

impl Drop for Pages {
    fn drop(&mut self) {
        self.bytes_mut().zeroize();
        // SAFETY: this value's own mapping, not used again. Unmapping unlocks.
        unsafe { libc::munmap(self.at.as_ptr().cast(), self.len) };
    }
}

/// One value in locked pages.
pub(super) struct Own<T> {
    pages: Pages,
    _holds: std::marker::PhantomData<T>,
}

impl<T> Own<T> {
    pub(super) fn new(value: T) -> Option<Self> {
        const { assert!(align_of::<T>() <= 4096) };
        let pages = Pages::locked(size_of::<T>())?;
        // SAFETY: room for one `T`, aligned to a page.
        unsafe { pages.start().cast::<T>().write(value) };
        Some(Self {
            pages,
            _holds: std::marker::PhantomData,
        })
    }
}

impl<T> Deref for Own<T> {
    type Target = T;
    fn deref(&self) -> &T {
        // SAFETY: written in `new`, dropped only with `self`.
        unsafe { &*self.pages.start().cast::<T>() }
    }
}

impl<T> DerefMut for Own<T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: as above, and borrowed mutably.
        unsafe { &mut *self.pages.start().cast::<T>() }
    }
}

impl<T> Drop for Own<T> {
    fn drop(&mut self) {
        // SAFETY: the value written in `new`, once. Its pages are wiped next.
        unsafe { self.pages.start().cast::<T>().drop_in_place() };
    }
}

/// Nothing of this process in a core dump.
pub(crate) fn no_core() {
    let mut now = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: a plain struct that lives through both calls.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_CORE, &mut now) == 0 {
            now.rlim_cur = 0;
            libc::setrlimit(libc::RLIMIT_CORE, &now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the kernel says about the mapping that holds `at`.
    fn flags(at: *const u8) -> String {
        let maps = std::fs::read_to_string("/proc/self/smaps").unwrap();
        let mut inside = false;
        for line in maps.lines() {
            let range = line.split(' ').next().unwrap_or_default();
            if let Some((from, to)) = range.split_once('-')
                && let (Ok(from), Ok(to)) = (
                    usize::from_str_radix(from, 16),
                    usize::from_str_radix(to, 16),
                )
            {
                inside = (from..to).contains(&(at as usize));
            }
            if inside && line.starts_with("VmFlags:") {
                return line.to_owned();
            }
        }
        panic!("no mapping")
    }

    #[test]
    fn a_key_lies_in_locked_pages_outside_core_dumps() {
        let own = Own::new([7u8; 32]).unwrap();
        let flags = flags(own.pages.start());
        // `lo` locked, `dd` not dumped.
        assert!(flags.contains(" lo") && flags.contains(" dd"), "{flags}");
        assert_eq!(*own, [7; 32]);
    }
}
