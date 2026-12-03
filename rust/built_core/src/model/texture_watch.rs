// SPDX-License-Identifier: GPL-3.0-or-later
//! Cache stamps while the kernel watches the file and its containing path.
//! Replacements, writes and directory moves invalidate the cached metadata.
use std::{
    collections::HashMap,
    fs::{File, Metadata, OpenOptions},
    io, mem,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

type Stamp = (u64, u128);

fn metadata_stamp(meta: &Metadata) -> Option<Stamp> {
    Some((
        meta.len(),
        meta.modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos(),
    ))
}

struct Watches {
    queue: OwnedFd,
    budget: usize,
    directories: HashMap<PathBuf, File>,
    files: HashMap<PathBuf, (File, Stamp)>,
}

impl Watches {
    fn new() -> Option<Self> {
        let fd = unsafe { libc::kqueue() };
        if fd < 0 {
            return None;
        }
        let queue = unsafe { OwnedFd::from_raw_fd(fd) };
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            return None;
        }
        let mut limits = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limits) } < 0 {
            return None;
        }
        Some(Self {
            queue,
            budget: (limits.rlim_cur as usize / 8).min(512),
            directories: HashMap::new(),
            files: HashMap::new(),
        })
    }

    fn watch(&self, path: &Path, flags: u32) -> io::Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_EVTONLY | libc::O_NOFOLLOW)
            .open(path)?;
        let change = libc::kevent {
            ident: file.as_raw_fd() as _,
            filter: libc::EVFILT_VNODE,
            flags: libc::EV_ADD | libc::EV_CLEAR,
            fflags: flags,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        let rc = unsafe {
            libc::kevent(
                self.queue.as_raw_fd(),
                &change,
                1,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
            )
        };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(file)
    }

    fn poll(&mut self) {
        let timeout = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let mut events: [libc::kevent; 32] = unsafe { mem::zeroed() };
        loop {
            let count = unsafe {
                libc::kevent(
                    self.queue.as_raw_fd(),
                    std::ptr::null(),
                    0,
                    events.as_mut_ptr(),
                    events.len() as _,
                    &timeout,
                )
            };
            if count == 0 {
                break;
            }
            if count < 0 {
                self.files.clear();
                self.directories.clear();
                break;
            }
            for event in &events[..count as usize] {
                let fd = event.ident as i32;
                if self.directories.values().any(|dir| dir.as_raw_fd() == fd) {
                    self.files.clear();
                    self.directories.clear();
                    return;
                }
                self.files.retain(|_, (file, _)| file.as_raw_fd() != fd);
            }
        }
    }

    fn stamp(&mut self, path: &Path) -> Option<Stamp> {
        self.poll();
        if let Some((_, stamp)) = self.files.get(path) {
            return Some(*stamp);
        }
        let meta = path.metadata().ok()?;
        let stamp = metadata_stamp(&meta)?;
        // Aliases and files beyond the descriptor budget use normal metadata
        // checks. A failed watch also leaves the ordinary file path usable.
        if self.files.len() + self.directories.len() + path.ancestors().count() > self.budget
            || !meta.is_file()
            || path.canonicalize().ok().as_deref() != Some(path)
        {
            return Some(stamp);
        }
        let moved = libc::NOTE_RENAME | libc::NOTE_DELETE | libc::NOTE_REVOKE;
        for parent in path.ancestors().skip(1) {
            if !self.directories.contains_key(parent) {
                let Ok(dir) = self.watch(parent, moved) else {
                    return Some(stamp);
                };
                self.directories.insert(parent.to_owned(), dir);
            }
        }
        if let Ok(file) = self.watch(
            path,
            moved | libc::NOTE_WRITE | libc::NOTE_EXTEND | libc::NOTE_ATTRIB | libc::NOTE_LINK,
        ) {
            if let Ok(actual) = file.metadata() {
                if actual.dev() == meta.dev() && actual.ino() == meta.ino() {
                    let stamp = metadata_stamp(&actual)?;
                    self.files.insert(path.to_owned(), (file, stamp));
                    return Some(stamp);
                }
            }
        }
        Some(stamp)
    }
}

pub(super) fn stamp(path: &Path) -> Option<Stamp> {
    static WATCHES: LazyLock<Mutex<Option<Watches>>> = LazyLock::new(|| Mutex::new(Watches::new()));
    match WATCHES.lock().ok()?.as_mut() {
        Some(watches) => watches.stamp(path),
        None => metadata_stamp(&path.metadata().ok()?),
    }
}
