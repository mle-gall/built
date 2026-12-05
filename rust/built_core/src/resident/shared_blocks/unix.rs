// SPDX-License-Identifier: GPL-3.0-or-later
use std::{io, ptr::NonNull};

pub(super) fn page_size() -> io::Result<usize> {
    let n = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    usize::try_from(n)
        .ok()
        .filter(|n| n.is_power_of_two())
        .ok_or_else(|| io::ErrorKind::InvalidInput.into())
}

#[cfg(not(target_os = "macos"))]
mod backing {
    use super::*;
    use std::{
        fs::File,
        io::{Seek, SeekFrom, Write},
        os::fd::AsRawFd,
        sync::Arc,
    };
    #[derive(Default)]
    pub(crate) struct Arena {
        file: Option<Arc<File>>,
        end: u64,
    }
    pub(crate) struct Backing {
        file: Arc<File>,
        offset: u64,
    }

    impl Arena {
        pub(crate) fn store(&mut self, data: &[u8], page: usize) -> io::Result<Backing> {
            if self.file.is_none() {
                self.file = Some(Arc::new(tempfile::tempfile()?));
            }
            let file = self.file.as_ref().unwrap();
            let mut stream = file.as_ref();
            stream.seek(SeekFrom::Start(self.end))?;
            stream.write_all(data)?;
            let offset = self.end;
            self.end += data.len().next_multiple_of(page) as u64;
            Ok(Backing {
                file: file.clone(),
                offset,
            })
        }
    }

    impl Backing {
        pub(super) unsafe fn map(&self, target: *mut u8, len: usize) -> io::Result<()> {
            let mapped = libc::mmap(
                target.cast(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_FIXED,
                self.file.as_raw_fd(),
                self.offset as libc::off_t,
            );
            if mapped == libc::MAP_FAILED {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }
}

#[cfg(target_os = "macos")]
mod backing {
    use super::*;
    #[derive(Default)]
    pub(crate) struct Arena;
    pub(crate) struct Backing(View);
    unsafe impl Send for Backing {}
    unsafe impl Sync for Backing {}

    extern "C" {
        fn mach_vm_remap(
            target_task: u32,
            at: *mut u64,
            size: u64,
            mask: u64,
            flags: i32,
            source_task: u32,
            source: u64,
            copy: i32,
            current: *mut i32,
            maximum: *mut i32,
            inheritance: i32,
        ) -> i32;
    }

    impl Arena {
        pub(crate) fn store(&mut self, data: &[u8], _page: usize) -> io::Result<Backing> {
            let view = View::reserve(data.len())?;
            unsafe {
                std::ptr::copy_nonoverlapping(data.as_ptr(), view.ptr.as_ptr(), data.len());
            }
            Ok(Backing(view))
        }
    }
    // Remapping an existing range is atomic with respect to readers. A
    // private view initially snapshots the immutable backing. On suspend
    // the same view keeps its own object, including previously dirtied pages.
    #[allow(deprecated)]
    unsafe fn remap(
        source: *mut u8,
        target: *mut u8,
        len: usize,
        snapshot: bool,
    ) -> io::Result<()> {
        let task = libc::mach_task_self();
        let (mut current, mut maximum) = (0, 0);
        let mut addr = target as u64;
        let kr = mach_vm_remap(
            task,
            &mut addr,
            len as u64,
            0,
            libc::VM_FLAGS_OVERWRITE,
            task,
            source as u64,
            i32::from(snapshot),
            &mut current,
            &mut maximum,
            libc::VM_INHERIT_NONE,
        );
        if kr != 0 {
            return Err(io::Error::other(format!("draw mapping failed ({kr})")));
        }
        Ok(())
    }
    impl Backing {
        pub(super) unsafe fn map(&self, target: *mut u8, len: usize) -> io::Result<()> {
            remap(self.0.ptr.as_ptr(), target, len, true)
        }
    }
    impl View {
        pub(in crate::resident::shared_blocks) fn suspend(&self) {
            // Darwin charges touched anonymous aliases to each view. Drop
            // this inactive alias's translations while preserving its address
            // and contents for every outstanding NumPy or picking reference.
            let at = self.ptr.as_ptr();
            let _ = unsafe { remap(at, at, self.len, false) };
        }
    }
}
pub(super) use backing::{Arena, Backing};

/// mmap owns this entire address range before any fixed mapping is installed.
pub(super) struct View {
    pub(super) ptr: NonNull<u8>,
    len: usize,
}

impl View {
    pub(super) fn reserve(len: usize) -> io::Result<Self> {
        let base = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
                -1,
                0,
            )
        };
        if base == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            ptr: NonNull::new(base.cast()).unwrap(),
            len,
        })
    }
    pub(super) fn install(
        &mut self,
        at: usize,
        len: usize,
        backing: Option<&Backing>,
    ) -> io::Result<()> {
        assert!(at <= self.len && len <= self.len - at);
        if let Some(b) = backing {
            let target = unsafe { self.ptr.as_ptr().add(at) };
            unsafe {
                b.map(target, len)?;
            }
        }
        Ok(())
    }
}
impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.ptr.as_ptr().cast(), self.len);
        }
    }
}
