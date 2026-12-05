// SPDX-License-Identifier: GPL-3.0-or-later
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut, NonNull},
};
use windows_sys::Win32::{
    Foundation::INVALID_HANDLE_VALUE,
    System::{
        Memory::*,
        SystemInformation::{GetSystemInfo, SYSTEM_INFO},
        Threading::GetCurrentProcess,
    },
};

pub(super) fn page_size() -> io::Result<usize> {
    let mut info = SYSTEM_INFO::default();
    unsafe {
        GetSystemInfo(&mut info);
    }
    Ok(info.dwPageSize as usize)
}

#[derive(Default)]
pub(super) struct Arena;
pub(super) struct Backing(OwnedHandle);

impl Arena {
    pub(super) fn store(&mut self, data: &[u8], page: usize) -> io::Result<Backing> {
        let len = data.len().next_multiple_of(page) as u64;
        let section = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                null(),
                PAGE_READWRITE,
                (len >> 32) as u32,
                len as u32,
                null(),
            )
        };
        if section.is_null() {
            return Err(io::Error::last_os_error());
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(section) };
        let view = unsafe { MapViewOfFile(section, FILE_MAP_WRITE, 0, 0, 0) };
        if view.Value.is_null() {
            return Err(io::Error::last_os_error());
        }
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr(), view.Value.cast(), data.len());
            UnmapViewOfFile(view);
        }
        Ok(Backing(handle))
    }
}

/// Split the reserved placeholder in ascending order. Every split becomes
/// either a private allocation or a copy-on-write section view.
pub(super) struct View {
    pub(super) ptr: NonNull<u8>,
    end: usize,
    cursor: usize,
    pieces: Vec<(usize, bool)>,
}
impl View {
    pub(super) fn reserve(bytes: usize) -> io::Result<Self> {
        let end = bytes.next_multiple_of(page_size()?);
        let base = unsafe {
            VirtualAlloc2(
                GetCurrentProcess(),
                null(),
                end,
                MEM_RESERVE | MEM_RESERVE_PLACEHOLDER,
                PAGE_NOACCESS,
                null_mut(),
                0,
            )
        };
        Ok(Self {
            ptr: NonNull::new(base.cast()).ok_or_else(io::Error::last_os_error)?,
            end,
            cursor: 0,
            pieces: Vec::new(),
        })
    }

    pub(super) fn install(
        &mut self,
        at: usize,
        bytes: usize,
        backing: Option<&Backing>,
    ) -> io::Result<()> {
        let len = bytes.next_multiple_of(page_size()?);
        assert!(self.cursor == at && len <= self.end - at);
        let target = unsafe { self.ptr.as_ptr().add(at).cast() };
        if at + len < self.end
            && unsafe { VirtualFree(target, len, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        // Even if replacement fails, this split placeholder needs release.
        self.cursor += len;
        self.pieces.push((at, false));
        let base = unsafe {
            match backing {
                Some(b) => {
                    MapViewOfFile3(
                        b.0.as_raw_handle(),
                        GetCurrentProcess(),
                        target,
                        0,
                        len,
                        MEM_REPLACE_PLACEHOLDER,
                        PAGE_WRITECOPY,
                        null_mut(),
                        0,
                    )
                    .Value
                }
                None => VirtualAlloc2(
                    GetCurrentProcess(),
                    target,
                    len,
                    MEM_RESERVE | MEM_COMMIT | MEM_REPLACE_PLACEHOLDER,
                    PAGE_READWRITE,
                    null_mut(),
                    0,
                ),
            }
        };
        if base.is_null() {
            return Err(io::Error::last_os_error());
        }
        self.pieces.last_mut().unwrap().1 = backing.is_some();
        Ok(())
    }
}
impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            for &(at, mapped) in &self.pieces {
                let base = self.ptr.as_ptr().add(at).cast();
                if mapped {
                    UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: base });
                } else {
                    VirtualFree(base, 0, MEM_RELEASE);
                }
            }
            if self.cursor < self.end {
                VirtualFree(self.ptr.as_ptr().add(self.cursor).cast(), 0, MEM_RELEASE);
            }
        }
    }
}
