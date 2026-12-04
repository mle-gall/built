//! Triangle incidence in the original vertex slots. Paint variants with the
//! same geometry may share this plan: only the current indices select sides.
//!
//! An edit rewrites a few triangles of a big prototype and shifts the rest:
//! `update` pairs the old and new streams element by element
//! (`align::runs_by`) and keeps what it derived from the paired ones, so
//! only the new triangles and edges are looked up again.
use crate::edges::{key, words, FastHash, Words};
use std::collections::HashMap;
use std::hash::BuildHasherDefault;

#[derive(Default)]
pub(super) struct Topology {
    triangles: Vec<([u32; 3], [f32; 3])>,
    /// Each side's two end positions, in the order first met.
    endpoints: Vec<[u8; 24]>,
    hard: Vec<u32>,
    hidden: Vec<u32>,
    slots: HashMap<Words, u32, BuildHasherDefault<FastHash>>,
    /// The positions the streams were built from (what `update` pairs).
    corners: Vec<[u8; 36]>,
    hard_ends: Vec<[u8; 24]>,
    hidden_ends: Vec<[u8; 24]>,
}

type Normal = [f32; 3];
#[derive(Default, Clone, Copy)]
struct Side {
    normals: [Normal; 2],
    explicit: bool,
    suppressed: bool,
}

fn position(points: &[u8], i: usize) -> &[u8] {
    &points[i * 28..i * 28 + 12]
}

fn corners(points: &[u8], a: usize) -> [u8; 36] {
    let mut out = [0; 36];
    for k in 0..3 {
        out[k * 12..k * 12 + 12].copy_from_slice(position(points, a + k));
    }
    out
}

fn ends(points: &[u8], a: usize) -> [u8; 24] {
    let mut out = [0; 24];
    out[..12].copy_from_slice(position(points, a));
    out[12..].copy_from_slice(position(points, a + 1));
    out
}

// Past this window or this many unpaired elements an edit is not local.
const WINDOW: usize = 512;

impl Topology {
    pub fn bytes(&self) -> usize {
        self.triangles.capacity() * std::mem::size_of::<([u32; 3], [f32; 3])>()
            + self.endpoints.capacity() * 24
            + (self.hard.capacity() + self.hidden.capacity()) * 4
            + self.slots.capacity() * (std::mem::size_of::<(Words, u32)>() + 1)
            + self.corners.capacity() * 36
            + (self.hard_ends.capacity() + self.hidden_ends.capacity()) * 24
    }
    pub fn valid_shape(&self, faces: usize, hard: usize, ghosts: usize) -> bool {
        self.triangles.len() * 3 == faces
            && self.hard.len() * 2 == hard
            && self.hidden.len() * 2 == ghosts
    }

    fn side(&mut self, points: &[u8], a: usize, b: usize) -> u32 {
        let (pa, pb) = (position(points, a), position(points, b));
        let k = words(&key(pa, pb));
        let endpoints = &mut self.endpoints;
        *self.slots.entry(k).or_insert_with(|| {
            let mut e = [0; 24];
            e[..12].copy_from_slice(pa);
            e[12..].copy_from_slice(pb);
            endpoints.push(e);
            (endpoints.len() - 1) as u32
        })
    }

    fn triangle(&mut self, points: &[u8], a: usize) -> ([u32; 3], [f32; 3]) {
        let vector =
            |i: usize| glam::Vec3::from_array(bytemuck::pod_read_unaligned(position(points, i)));
        let (b, c) = (a + 1, a + 2);
        let normal = (vector(b) - vector(a))
            .cross(vector(c) - vector(a))
            .normalize_or_zero()
            .to_array();
        ([self.side(points, a, b), self.side(points, b, c), self.side(points, c, a)], normal)
    }

    pub fn new(
        points: &[u8],
        faces: usize,
        hard: std::ops::Range<usize>,
        hidden: std::ops::Range<usize>,
    ) -> Self {
        let mut result = Self::default();
        for a in (0..faces).step_by(3) {
            let t = result.triangle(points, a);
            result.triangles.push(t);
            result.corners.push(corners(points, a));
        }
        for i in hard.step_by(2) {
            let id = result.side(points, i, i + 1);
            result.hard.push(id);
            result.hard_ends.push(ends(points, i));
        }
        for i in hidden.step_by(2) {
            let id = result.side(points, i, i + 1);
            result.hidden.push(id);
            result.hidden_ends.push(ends(points, i));
        }
        result
    }

    /// Follow an edit of the same prototype: false (unchanged) when the new
    /// streams are not a local edit of the old ones; build afresh then.
    /// Sides no triangle uses any more stay in the table and never draw.
    pub fn update(
        &mut self,
        points: &[u8],
        faces: usize,
        hard: std::ops::Range<usize>,
        hidden: std::ops::Range<usize>,
    ) -> bool {
        let (nt, nh, ng) = (faces / 3, hard.len() / 2, hidden.len() / 2);
        let (h0, g0) = (hard.start, hidden.start);
        let same_tri = |i: usize, j: usize| self.corners[i] == corners(points, 3 * j);
        let same_hard = |i: usize, j: usize| self.hard_ends[i] == ends(points, h0 + 2 * j);
        let same_hidden = |i: usize, j: usize| self.hidden_ends[i] == ends(points, g0 + 2 * j);
        let Some(tri_runs) = crate::align::runs_by(self.triangles.len(), nt, same_tri, WINDOW, 4) else { return false };
        let Some(hard_runs) = crate::align::runs_by(self.hard.len(), nh, same_hard, WINDOW, 4) else { return false };
        let Some(hidden_runs) = crate::align::runs_by(self.hidden.len(), ng, same_hidden, WINDOW, 4) else { return false };
        let paired = |runs: &[(usize, usize, usize)]| runs.iter().map(|r| r.2).sum::<usize>();
        let unpaired = (nt - paired(&tri_runs)) + (nh - paired(&hard_runs)) + (ng - paired(&hidden_runs));
        // Sides no triangle uses any more pile up over many edits: past a
        // bound, a fresh build drops them.
        if unpaired > 4096 + nt / 16 || self.endpoints.len() > 2 * nt + nh + ng + 65536 {
            return false;
        }
        // Each new element: the paired old one's entry, else looked up.
        fn follow<T: Copy, P: Copy>(
            runs: &[(usize, usize, usize)], n: usize, old: &[T], old_pos: &[P],
            mut fresh: impl FnMut(usize) -> (T, P),
        ) -> (Vec<T>, Vec<P>) {
            let (mut items, mut pos) = (Vec::with_capacity(n), Vec::with_capacity(n));
            let mut j = 0;
            for &(o, k, len) in runs.iter().chain(std::iter::once(&(old.len(), n, 0))) {
                while j < k {
                    let (t, p) = fresh(j);
                    items.push(t);
                    pos.push(p);
                    j += 1;
                }
                items.extend_from_slice(&old[o..o + len]);
                pos.extend_from_slice(&old_pos[o..o + len]);
                j += len;
            }
            (items, pos)
        }
        let (old_t, old_c) = (std::mem::take(&mut self.triangles), std::mem::take(&mut self.corners));
        let (t, c) = follow(&tri_runs, nt, &old_t, &old_c, |j| (self.triangle(points, 3 * j), corners(points, 3 * j)));
        self.triangles = t;
        self.corners = c;
        let (old_h, old_e) = (std::mem::take(&mut self.hard), std::mem::take(&mut self.hard_ends));
        let (h, e) = follow(&hard_runs, nh, &old_h, &old_e, |j| (self.side(points, h0 + 2 * j, h0 + 2 * j + 1), ends(points, h0 + 2 * j)));
        self.hard = h;
        self.hard_ends = e;
        let (old_g, old_e) = (std::mem::take(&mut self.hidden), std::mem::take(&mut self.hidden_ends));
        let (g, e) = follow(&hidden_runs, ng, &old_g, &old_e, |j| (self.side(points, g0 + 2 * j, g0 + 2 * j + 1), ends(points, g0 + 2 * j)));
        self.hidden = g;
        self.hidden_ends = e;
        true
    }

    pub fn records(
        &self,
        points: &[u8],
        face: &[u32],
        edges: &[u32],
        hidden: &[u32],
        edge_at: usize,
        hidden_at: usize,
    ) -> Vec<u8> {
        let mut state = vec![Side::default(); self.endpoints.len()];
        for triangle in face.chunks_exact(3) {
            let (sides, n) = self.triangles[triangle[0] as usize / 3];
            for i in sides {
                let normals = &mut state[i as usize].normals;
                if normals[0] == [0.; 3] {
                    normals[0] = n;
                } else {
                    normals[1] = n;
                }
            }
        }
        for (pairs, active, base, hard) in [
            (&self.hard, edges, edge_at, true),
            (&self.hidden, hidden, hidden_at, false),
        ] {
            let mut shown = active.chunks_exact(2).peekable();
            for (i, &id) in pairs.iter().enumerate() {
                if shown.peek().is_some_and(|p| p[0] as usize == base + i * 2) {
                    shown.next();
                    state[id as usize].explicit |= hard;
                } else {
                    state[id as usize].suppressed = true;
                }
            }
        }
        let mut out = Vec::with_capacity(edges.len() / 2 * 48);
        let mut record = |a: &[u8], b: &[u8], ns: [Normal; 2], soft: bool| {
            out.extend_from_slice(a);
            out.extend_from_slice(b);
            let n = if soft { ns[0].map(|x| x * 2.) } else { ns[0] };
            out.extend_from_slice(bytemuck::cast_slice(&n));
            out.extend_from_slice(bytemuck::cast_slice(&ns[1]));
        };
        for edge in edges.chunks_exact(2) {
            let i = (edge[0] as usize - edge_at) / 2;
            record(
                position(points, edge[0] as usize),
                position(points, edge[1] as usize),
                state[self.hard[i] as usize].normals,
                false,
            );
        }
        for (e, s) in self.endpoints.iter().zip(state) {
            if s.explicit || s.suppressed || s.normals[0] == [0.; 3] {
                continue;
            }
            if s.normals[1] == [0.; 3]
                || glam::Vec3::from(s.normals[0]).dot(glam::Vec3::from(s.normals[1])) < 0.99999
            {
                record(&e[..12], &e[12..], s.normals, true);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coplanar_seam_becomes_a_profile_until_its_own_tag_is_hidden() {
        let a = [0., 0., 0.];
        let b = [1., 0., 0.];
        let c = [0., 1., 0.];
        let d = [1., 1., 0.];
        // Two coplanar triangles, four hard outer edges, one soft seam.
        let mut vertices = Vec::new();
        for p in [a, b, c, b, d, c, a, b, a, c, b, d, d, c, b, c] {
            vertices.extend_from_slice(bytemuck::cast_slice::<f32, u8>(&p));
            vertices.extend_from_slice(&[0; 16]);
        }
        let topology = Topology::new(&vertices, 6, 6..14, 14..16);
        let hard = [6, 7, 8, 9, 10, 11, 12, 13];
        let seam = [14, 15];
        let both = topology.records(&vertices, &[0, 1, 2, 3, 4, 5], &hard, &seam, 6, 14);
        assert_eq!(both.len(), 4 * 48);
        let one = topology.records(&vertices, &[3, 4, 5], &hard, &seam, 6, 14);
        assert_eq!(one.len(), 5 * 48);
        let normal: [f32; 3] = bytemuck::pod_read_unaligned(&one[4 * 48 + 24..4 * 48 + 36]);
        assert_eq!(normal, [0., 0., 2.]);
        let hidden = topology.records(&vertices, &[3, 4, 5], &hard, &[], 6, 14);
        assert_eq!(hidden.len(), 4 * 48);
    }

    fn vertex(out: &mut Vec<u8>, p: [f32; 3]) {
        out.extend_from_slice(bytemuck::cast_slice(&p));
        out.extend_from_slice(&[0; 16]);
    }

    /// A strip of unit quads (two triangles each), then each quad's four
    /// sides as hard edges, except the ones `skip` names; `split` cuts quad
    /// k's first triangle in two at its long side's middle.
    fn strip(n: usize, z: impl Fn(usize) -> f32, split: Option<usize>) -> (Vec<u8>, usize, usize) {
        let mut v = Vec::new();
        for k in 0..n {
            let (x, y) = (k as f32, 0.);
            let p = |dx: f32, dy: f32, i: usize| [x + dx, y + dy, z(k + i)];
            let (a, b, c, d) = (p(0., 0., 0), p(1., 0., 1), p(1., 1., 1), p(0., 1., 0));
            if split == Some(k) {
                let m = [(a[0] + c[0]) / 2., (a[1] + c[1]) / 2., (a[2] + c[2]) / 2.];
                for t in [[a, b, m], [m, b, c]] {
                    for q in t { vertex(&mut v, q); }
                }
            } else {
                for q in [a, b, c] { vertex(&mut v, q); }
            }
            for q in [a, c, d] { vertex(&mut v, q); }
        }
        let faces = v.len() / 28;
        for k in 0..n {
            let x = k as f32;
            let p = |dx: f32, dy: f32, i: usize| [x + dx, dy, z(k + i)];
            for (e, f) in [(p(0., 0., 0), p(1., 0., 1)), (p(1., 0., 1), p(1., 1., 1)), (p(0., 1., 0), p(1., 1., 1))] {
                vertex(&mut v, e);
                vertex(&mut v, f);
            }
        }
        (v, faces, faces)
    }

    /// The records as a set: a side's ends in either order draw the same.
    fn sorted(records: Vec<u8>) -> Vec<Vec<u8>> {
        let mut out: Vec<_> = records
            .chunks_exact(48)
            .map(|r| {
                let mut r = r.to_vec();
                if r[..12] > r[12..24] {
                    let (a, b) = r[..24].split_at_mut(12);
                    a.swap_with_slice(b);
                }
                r
            })
            .collect();
        out.sort();
        out
    }

    #[test]
    fn an_updated_topology_draws_what_a_fresh_one_draws() {
        let bumpy = |i: usize| (i % 3) as f32 * 0.25;
        let n = 600;
        let (old, old_faces, _) = strip(n, bumpy, None);
        let (new, new_faces, _) = strip(n, bumpy, Some(300));
        let hard_of = |v: &Vec<u8>, faces: usize| faces..v.len() / 28;
        let mut topology = Topology::new(&old, old_faces, hard_of(&old, old_faces), 0..0);
        assert!(topology.update(&new, new_faces, hard_of(&new, new_faces), 0..0));
        let fresh = Topology::new(&new, new_faces, hard_of(&new, new_faces), 0..0);
        assert!(topology.valid_shape(new_faces, new.len() / 28 - new_faces, 0));
        // Every other triangle and every third hard edge drawn.
        let face: Vec<u32> = (0..new_faces as u32 / 3).filter(|t| t % 2 == 0).flat_map(|t| [3 * t, 3 * t + 1, 3 * t + 2]).collect();
        let edges: Vec<u32> = (new_faces as u32..new.len() as u32 / 28).step_by(2).enumerate()
            .filter(|(i, _)| i % 3 != 1).flat_map(|(_, e)| [e, e + 1]).collect();
        let at = new_faces;
        assert_eq!(
            sorted(topology.records(&new, &face, &edges, &[], at, at)),
            sorted(fresh.records(&new, &face, &edges, &[], at, at)),
        );
        // Not a local edit: the caller builds afresh.
        let (other, other_faces, _) = strip(n, |i| (i % 5) as f32, None);
        assert!(!topology.update(&other, other_faces, hard_of(&other, other_faces), 0..0));
    }
}
