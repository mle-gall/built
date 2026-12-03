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

    fn watch(&self, path: &Path, flags: u32, symlink: bool) -> io::Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(
                libc::O_EVTONLY
                    | if symlink {
                        libc::O_SYMLINK
                    } else {
                        libc::O_NOFOLLOW
                    },
            )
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
        // A lexical parent can be a symlink, including the system temporary
        // directory. Watch the link and its resolved parents before caching.
        if !path.is_absolute()
            || !meta.is_file()
            || self.files.len() + self.directories.len() >= self.budget
        {
            return Some(stamp);
        }
        let moved = libc::NOTE_RENAME | libc::NOTE_DELETE | libc::NOTE_REVOKE;
        let mut pending = vec![path.to_owned()];
        let mut links = 0;
        while let Some(route) = pending.pop() {
            for ancestor in route.ancestors() {
                let Ok(kind) = ancestor.symlink_metadata() else {
                    return Some(stamp);
                };
                let link = kind.is_symlink();
                if !(kind.is_dir() || link) {
                    continue;
                }
                if !self.directories.contains_key(ancestor) {
                    if self.directories.len() + self.files.len() >= self.budget {
                        return Some(stamp);
                    }
                    let Ok(watch) = self.watch(ancestor, moved, link) else {
                        return Some(stamp);
                    };
                    self.directories.insert(ancestor.to_owned(), watch);
                }
                if link {
                    links += 1;
                    if links > 40 {
                        return Some(stamp);
                    }
                    let Ok(target) = ancestor.read_link() else {
                        return Some(stamp);
                    };
                    let Some(parent) = ancestor.parent() else {
                        return Some(stamp);
                    };
                    pending.push(parent.join(target));
                }
            }
        }
        let Ok(resolved) = path.canonicalize() else {
            return Some(stamp);
        };
        // Parents below a symlink also have canonical names. Their lexical
        // directory descriptors above already follow the same inodes.
        if let Ok(file) = self.watch(
            &resolved,
            moved | libc::NOTE_WRITE | libc::NOTE_EXTEND | libc::NOTE_ATTRIB | libc::NOTE_LINK,
            false,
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn cached_aliases_follow_file_writes_and_link_replacements() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path();
        for (dir, data) in [("a", "red"), ("b", "green")] {
            fs::create_dir(base.join(dir)).unwrap();
            fs::write(base.join(dir).join("image"), data).unwrap();
        }
        let alias = base.join("alias");
        symlink("a", &alias).unwrap();
        let image = alias.join("image");
        let mut watch = Watches::new().unwrap();
        assert_eq!(watch.stamp(&image).unwrap().0, 3);
        assert!(watch.files.contains_key(&image));
        fs::write(base.join("a/image"), "blue").unwrap();
        assert_eq!(watch.stamp(&image).unwrap().0, 4);
        symlink("b", base.join("next")).unwrap();
        fs::rename(base.join("next"), alias).unwrap();
        assert_eq!(watch.stamp(&image).unwrap().0, 5);
    }
}
