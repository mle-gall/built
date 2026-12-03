//! Triangle incidence in the original vertex slots. Paint variants with the
//! same geometry may share this plan: only the current indices select sides.
use crate::edges::{key, words, FastHash, Words};
use std::collections::HashMap;
use std::hash::BuildHasherDefault;

#[derive(Default)]
pub(super) struct Topology {
    triangles: Vec<([u32; 3], [f32; 3])>,
    endpoints: Vec<[u32; 2]>,
    hard: Vec<u32>,
    hidden: Vec<u32>,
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

impl Topology {
    pub fn bytes(&self) -> usize {
        self.triangles.capacity() * std::mem::size_of::<([u32; 3], [f32; 3])>()
            + self.endpoints.capacity() * 8
            + (self.hard.capacity() + self.hidden.capacity()) * 4
    }
    pub fn valid_shape(&self, faces: usize, hard: usize, ghosts: usize) -> bool {
        self.triangles.len() * 3 == faces
            && self.hard.len() * 2 == hard
            && self.hidden.len() * 2 == ghosts
    }
    pub fn new(
        points: &[u8],
        faces: usize,
        hard: std::ops::Range<usize>,
        hidden: std::ops::Range<usize>,
    ) -> Self {
        let mut result = Self::default();
        let mut slots: HashMap<Words, u32, BuildHasherDefault<FastHash>> = HashMap::default();
        let mut side = |a: usize, b: usize| {
            let k = words(&key(position(points, a), position(points, b)));
            *slots.entry(k).or_insert_with(|| {
                let id = result.endpoints.len() as u32;
                result.endpoints.push([a as u32, b as u32]);
                id
            })
        };
        let vector =
            |i: usize| glam::Vec3::from_array(bytemuck::pod_read_unaligned(position(points, i)));
        for a in (0..faces).step_by(3) {
            let (b, c) = (a + 1, a + 2);
            let normal = (vector(b) - vector(a))
                .cross(vector(c) - vector(a))
                .normalize_or_zero()
                .to_array();
            result
                .triangles
                .push(([side(a, b), side(b, c), side(c, a)], normal));
        }
        result.hard = hard.step_by(2).map(|i| side(i, i + 1)).collect();
        result.hidden = hidden.step_by(2).map(|i| side(i, i + 1)).collect();
        result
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
        let mut record = |a: usize, b: usize, ns: [Normal; 2], soft: bool| {
            out.extend_from_slice(position(points, a));
            out.extend_from_slice(position(points, b));
            let n = if soft { ns[0].map(|x| x * 2.) } else { ns[0] };
            out.extend_from_slice(bytemuck::cast_slice(&n));
            out.extend_from_slice(bytemuck::cast_slice(&ns[1]));
        };
        for edge in edges.chunks_exact(2) {
            let i = (edge[0] as usize - edge_at) / 2;
            record(
                edge[0] as usize,
                edge[1] as usize,
                state[self.hard[i] as usize].normals,
                false,
            );
        }
        for (&[a, b], s) in self.endpoints.iter().zip(state) {
            if s.explicit || s.suppressed || s.normals[0] == [0.; 3] {
                continue;
            }
            if s.normals[1] == [0.; 3]
                || glam::Vec3::from(s.normals[0]).dot(glam::Vec3::from(s.normals[1])) < 0.99999
            {
                record(a as usize, b as usize, s.normals, true);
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
}
