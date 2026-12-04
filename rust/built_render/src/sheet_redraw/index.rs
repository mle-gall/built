//! Frames sharing a camera orientation share a paper-plane R-tree.
//! Projection avoids an arbitrary near/far cutoff for parallel views.
use super::Id;
use glam::DVec3;
use rstar::{
    primitives::{GeomWithData, Rectangle},
    RTree, AABB,
};
use std::collections::{HashMap, HashSet};

type Rect = AABB<[f64; 2]>;
type Entry = GeomWithData<Rectangle<[f64; 2]>, Id>;
pub type WorldBox = [[f64; 3]; 2];

#[derive(Default)]
pub(super) struct ScopeIndex {
    planes: HashMap<[[u64; 3]; 2], RTree<Entry>>,
    global: HashSet<Id>,
}

impl ScopeIndex {
    pub fn build(
        scopes: impl IntoIterator<Item = (Id, Option<([[f64; 3]; 3], [f64; 2])>)>,
    ) -> Self {
        let mut ix = Self::default();
        for (key, scope) in scopes {
            let Some(([eye, r, u], half)) = scope else {
                ix.global.insert(key);
                continue;
            };
            let axes = [r, u].map(DVec3::from_array);
            let xy = axes.map(|axis| axis.dot(DVec3::from_array(eye)));
            let rect = Rect::from_corners(
                [xy[0] - half[0], xy[1] - half[1]],
                [xy[0] + half[0], xy[1] + half[1]],
            );
            ix.planes
                .entry([r, u].map(|a| a.map(f64::to_bits)))
                .or_default()
                .insert(Entry::new(Rectangle::from_aabb(rect), key));
        }
        ix
    }

    pub fn hits(&self, boxes: &[WorldBox], out: &mut HashSet<Id>) {
        out.extend(&self.global);
        for (bits, tree) in &self.planes {
            let axes = bits.map(|a| DVec3::from_array(a.map(f64::from_bits)));
            for bounds in boxes {
                let [lo, hi] = bounds.map(DVec3::from_array);
                let centre = (lo + hi) * 0.5;
                let half = (hi - lo) * 0.5;
                let c = axes.map(|a| a.dot(centre));
                let h = axes.map(|a| a.abs().dot(half) + 1e-8);
                let rect =
                    Rect::from_corners([c[0] - h[0], c[1] - h[1]], [c[0] + h[0], c[1] + h[1]]);
                out.extend(
                    tree.locate_in_envelope_intersecting(&rect)
                        .map(|row| row.data),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_edit_against_two_hundred_plans() {
        let ix = ScopeIndex::build((0..200).map(|i| {
            (
                i,
                Some((
                    [[10. * i as f64, 0., 0.], [1., 0., 0.], [0., 1., 0.]],
                    [2., 2.],
                )),
            )
        }));
        let mut hits = HashSet::new();
        let start = std::time::Instant::now();
        for _ in 0..1000 {
            hits.clear();
            ix.hits(&[[[37.9, 0., 91.], [38.1, 1., 92.]]], &mut hits);
            assert_eq!(hits.len(), 1);
            assert!(hits.contains(&4));
        }
        let us = start.elapsed().as_secs_f64() * 1000.;
        eprintln!("scope query, 200 frames: {us:.3} microseconds");
        assert!(us < 100.);
    }
}
