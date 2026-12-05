// SPDX-License-Identifier: GPL-3.0-or-later
//! Each view keeps a contiguous NumPy array over private mappings of the
//! source entry's immutable draw blocks. Boundary pages that span several
//! prototypes are interned separately from each prototype's interior.
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io,
    ops::{Deref, DerefMut, Range},
    sync::{Arc, Mutex, Weak},
};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as vm;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as vm;

#[derive(Default)]
pub(crate) struct Blocks {
    extents: Mutex<HashMap<[u8; 32], Weak<Extent>>>,
    phases: Mutex<HashMap<(String, usize), Weak<usize>>>,
}

pub(crate) type Owner = Option<Arc<Blocks>>;

/// A changed prototype order, subset or host prefix can shift the flat
/// arrays by a fraction of a page. Preserve a definition's page offset
/// across views when the padding is smaller than the geometry it saves.
#[pyo3::pyclass(frozen)]
pub(crate) struct Layout {
    owners: Vec<(Owner, Option<String>)>,
    pub(super) segments: Mutex<Vec<(usize, Owner)>>,
    phases: Mutex<Vec<Arc<usize>>>,
}

impl Layout {
    pub(super) fn new(owners: Vec<(Owner, Option<String>)>) -> Self {
        Self {
            owners,
            segments: Mutex::default(),
            phases: Mutex::default(),
        }
    }

    pub(super) fn pin<T>(&self, mapping: &mut Mapping<T>) {
        mapping.phases = std::mem::take(&mut *self.phases.lock().unwrap());
    }

    pub(crate) fn padding(&self, spans: &[usize]) -> Vec<usize> {
        let grain = vm::page_size().unwrap_or(4096) / 4;
        let mut pinned = self.phases.lock().unwrap();
        let mut first = 0;
        let mut segments = self.segments.lock().unwrap();
        let mut variants = HashMap::new();
        self.owners
            .iter()
            .zip(spans)
            .map(|((owner, key), &span)| {
                let mut pad = 0;
                if let (Some(owner), Some(key)) = (owner, key) {
                    let variant = variants.entry((Arc::as_ptr(owner), key)).or_insert(0);
                    let key = (key.clone(), *variant);
                    *variant += 1;
                    let mut phases = owner.phases.lock().unwrap();
                    let phase = phases.get(&key).and_then(Weak::upgrade).unwrap_or_else(|| {
                        let phase = Arc::new(first % grain);
                        phases.insert(key, Arc::downgrade(&phase));
                        phase
                    });
                    let needed = (*phase + grain - first % grain) % grain;
                    // Keep small, densely packed meshes compact. Boundary pages
                    // still share when their adjacent prototypes agree.
                    if needed < span && span >= grain {
                        pad = needed;
                    }
                    pinned.push(phase);
                }
                if pad > 0 {
                    segments.push((first, None));
                }
                first += pad;
                segments.push((first, owner.clone()));
                first += span;
                pad
            })
            .collect()
    }
}

struct Extent {
    backing: vm::Backing,
    bake: Arc<()>,
}
#[derive(Default)]
pub(super) struct Writer {
    arena: vm::Arena,
    bake: Arc<()>,
}

impl Blocks {
    fn intern(
        &self,
        digest: [u8; 32],
        data: &[u8],
        page: usize,
        writer: &mut Writer,
    ) -> io::Result<Arc<Extent>> {
        let mut index = self.extents.lock().unwrap();
        if let Some(extent) = index.get(&digest).and_then(Weak::upgrade) {
            return Ok(extent);
        }
        let extent = Arc::new(Extent {
            backing: writer.arena.store(data, page)?,
            bake: writer.bake.clone(),
        });
        index.insert(digest, Arc::downgrade(&extent));
        Ok(extent)
    }
    pub(super) fn prune(&self) {
        self.phases
            .lock()
            .unwrap()
            .retain(|_, value| value.strong_count() > 0);
        self.extents
            .lock()
            .unwrap()
            .retain(|_, value| value.strong_count() > 0);
    }
}

pub(super) struct Mapping<T> {
    view: vm::View,
    count: usize,
    pieces: Vec<(Range<usize>, Option<Arc<Extent>>)>,
    reused: usize,
    phases: Vec<Arc<usize>>,
    _element: std::marker::PhantomData<T>,
}

// The view exclusively owns its writable mapping and pins every backing.
unsafe impl<T: Send> Send for Mapping<T> {}
unsafe impl<T: Sync> Sync for Mapping<T> {}

impl<T: bytemuck::Pod> Mapping<T> {
    fn reserve(count: usize) -> io::Result<Self> {
        let len = count
            .checked_mul(std::mem::size_of::<T>())
            .ok_or(io::ErrorKind::InvalidInput)?;
        Ok(Self {
            view: vm::View::reserve(len)?,
            count,
            pieces: Vec::new(),
            reused: 0,
            phases: Vec::new(),
            _element: std::marker::PhantomData,
        })
    }

    pub(super) fn new(
        data: &[T],
        starts: &[(usize, Option<Arc<Blocks>>)],
        unit: usize,
        writer: &mut Writer,
    ) -> io::Result<Self> {
        let bytes = bytemuck::cast_slice::<T, u8>(data);
        let page = vm::page_size()?;
        let mut view = Self::reserve(data.len())?;
        let mut ranges = Vec::new();
        let mut code = 0;
        let mut at = 0;
        while at < bytes.len() {
            while code + 1 < starts.len() && starts[code + 1].0 * unit <= at {
                code += 1;
            }
            let next = starts.get(code + 1).map_or(bytes.len(), |(n, _)| n * unit);
            // Give the page that straddles a boundary its own backing. A new
            // neighbour then only changes this page in an otherwise identical bake.
            let end = (next / page * page)
                .max(at + page)
                .min(bytes.len())
                .min(at + page.max(1024 * 1024));
            let mut owner = starts[code].1.as_ref();
            for (_, other) in starts[code + 1..]
                .iter()
                .take_while(|(n, _)| n * unit < end)
            {
                if !owner
                    .zip(other.as_ref())
                    .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
                {
                    owner = None;
                    break;
                }
            }
            ranges.push((at..end, owner));
            at = end;
        }

        // Hash large bakes on the same worker pool as their geometry. Keep
        // allocation and publication ordered so each new extent is stored once.
        let digest = |(range, owner): &(Range<usize>, Option<&Arc<Blocks>>)| -> [u8; 32] {
            if owner.is_some() {
                Sha256::digest(&bytes[range.clone()]).into()
            } else {
                [0; 32]
            }
        };
        let hashes: Vec<_> = if bytes.len() >= 1024 * 1024 && ranges.len() > 1 {
            ranges.par_iter().map(digest).collect()
        } else {
            ranges.iter().map(digest).collect()
        };
        for ((range, owner), hash) in ranges.into_iter().zip(hashes) {
            let at = range.start;
            let end = range.end;
            let extent = owner
                .map(|o| o.intern(hash, &bytes[range], page, writer))
                .transpose()?;
            if extent
                .as_ref()
                .is_some_and(|b| !Arc::ptr_eq(&b.bake, &writer.bake))
            {
                view.reused += end - at;
            }
            view.install(at..end, extent)?;
            if owner.is_none() {
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        bytes.as_ptr().add(at),
                        view.view.ptr.as_ptr().add(at),
                        end - at,
                    );
                }
            }
        }
        Ok(view)
    }

    fn install(&mut self, range: Range<usize>, extent: Option<Arc<Extent>>) -> io::Result<()> {
        self.view.install(
            range.start,
            range.len(),
            extent.as_ref().map(|b| &b.backing),
        )?;
        self.pieces.push((range, extent));
        Ok(())
    }

    /// Keep clean pages shared even when an edit exhausts the append room.
    pub(super) fn grown(&self, count: usize) -> io::Result<Self> {
        let page = vm::page_size()?;
        let mut new = Self::reserve(count)?;
        new.phases.clone_from(&self.phases);
        for (range, extent) in &self.pieces {
            new.install(range.clone(), extent.clone())?;
        }
        let source: &[u8] = bytemuck::cast_slice(self);
        let end = source.len().next_multiple_of(page);
        let len = count * std::mem::size_of::<T>();
        if end < len {
            new.install(end..len, None)?;
        }
        let target: &mut [u8] = bytemuck::cast_slice_mut(&mut new[..self.count]);
        for (src, dst) in source.chunks(page).zip(target.chunks_mut(page)) {
            if src != dst {
                dst.copy_from_slice(src);
            }
        }
        Ok(new)
    }

    #[cfg(target_os = "macos")]
    pub(super) fn suspend(&self) {
        self.view.suspend();
    }

    pub(super) fn reused(&self) -> usize {
        self.reused
    }
}

impl<T> Deref for Mapping<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        unsafe { std::slice::from_raw_parts(self.view.ptr.as_ptr().cast(), self.count) }
    }
}
impl<T> DerefMut for Mapping<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        unsafe { std::slice::from_raw_parts_mut(self.view.ptr.as_ptr().cast(), self.count) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn growth_preserves_shared_contents_and_private_edits() {
        let page = vm::page_size().unwrap();
        let data = (0..page * 5 + 19)
            .map(|i| (i / 317) as u8)
            .collect::<Vec<_>>();
        let owner = Arc::new(Blocks::default());
        let starts = [
            (0, Some(owner.clone())),
            (page + 13, Some(owner.clone())),
            (3 * page + 9, Some(owner)),
        ];
        let first = Mapping::new(&data, &starts, 1, &mut Writer::default()).unwrap();
        let mut second = Mapping::new(&data, &starts, 1, &mut Writer::default()).unwrap();
        assert_eq!(second.reused(), data.len());
        second[page + 15] ^= 0xff;
        #[cfg(target_os = "macos")]
        second.suspend();
        assert_eq!(second[page + 15], data[page + 15] ^ 0xff);
        let mut grown = second.grown(data.len() + 2 * page).unwrap();
        assert_eq!(&grown[..data.len()], &*second);
        assert!(grown[data.len()..].iter().all(|&b| b == 0));
        grown[0] ^= 0xff;
        grown[data.len()] = 42;
        assert_eq!(&*first, data);
        assert_eq!(second[0], data[0]);
    }

    #[test]
    fn a_different_precision_bake_keeps_the_other_prototypes_shared() {
        let page = vm::page_size().unwrap();
        let src = vec![37u8; page * 9];
        let owner = Arc::new(Blocks::default());
        let starts = [
            (0, Some(owner.clone())),
            (page * 3, Some(owner.clone())),
            (page * 6, Some(owner)),
        ];
        let first = Mapping::new(&src, &starts, 1, &mut Writer::default()).unwrap();
        let mut variant = src.clone();
        variant[page * 3..page * 6].fill(15);
        let second = Mapping::new(&variant, &starts, 1, &mut Writer::default()).unwrap();
        assert_eq!(second.reused(), page * 6);
        assert_eq!(&*first, src);
        assert_eq!(&*second, variant);
    }
}
