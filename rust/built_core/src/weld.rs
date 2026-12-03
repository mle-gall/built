// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Marco Sumari Tellez and IngeTrazo contributors.
//! `built_core.lazy_mesh.weld` — what `Mesh.bulk_weld` makes of a batch of
//! points on an EMPTY mesh — with a hash map in place of the NumPy sorts:
//! the same cells (`np.round`, ties to even, of the float32 positions ×
//! 10⁴), the same "candidate" cells (a neighbouring cell in the batch),
//! one vertex per lone cell at its first point, and the candidates
//! replayed point by point with the 26-cell probe and Qt's float32
//! squared distance.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

type Cell = (i64, i64, i64);

/// Coordinate-only records name a shared endpoint by its exact value. Indexed
/// formats already supply identity and must bypass this map entirely.
#[derive(Default)]
pub(crate) struct CoordinateIndex {
    slots: std::collections::HashMap<[u64; 3], i64>,
    pub points: Vec<[f64; 3]>,
}

impl CoordinateIndex {
    fn key(p: [f64; 3]) -> [u64; 3] {
        p.map(|x| if x == 0.0 { 0 } else { x.to_bits() })
    }

    pub fn insert(&mut self, p: [f64; 3]) -> i64 {
        *self.slots.entry(Self::key(p)).or_insert_with(|| {
            let slot = self.points.len() as i64;
            self.points.push(p);
            slot
        })
    }

    pub fn get(&self, p: [f64; 3]) -> Option<u32> {
        self.slots.get(&Self::key(p)).map(|&i| i as u32)
    }
}

/// Multiply-and-rotate over the cell's three integers: these maps hold a few
/// million small keys and are never walked, so their order cannot reach the
/// result. The standard hasher was half the weld (#1092). A file crafted to
/// collide would only open slowly.
#[derive(Default)]
struct CellHasher(u64);

impl Hasher for CellHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_i64(b as i64);
        }
    }
    fn write_i64(&mut self, v: i64) {
        self.0 = (self.0.rotate_left(5) ^ v as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 29)
    }
}

type CellMap<V> = HashMap<Cell, V, BuildHasherDefault<CellHasher>>;

/// ``(vertex positions as float32, point → vertex, the point each vertex
/// was made at)``, vertices in the order bulk_weld's vertex list holds
/// them.
pub fn weld<T>(pos: &[[T; 3]], scale: f64, tol2: f64) -> (Vec<[T; 3]>, Vec<i64>, Vec<i64>)
where
    T: Copy + Into<f64>,
{
    let n = pos.len();
    let mut cell_of: Vec<Cell> = Vec::with_capacity(n);
    let mut index: CellMap<usize> = CellMap::with_capacity_and_hasher(n, Default::default());
    let mut cells: Vec<Cell> = Vec::new();
    let mut first: Vec<usize> = Vec::new();
    let mut point_cell: Vec<usize> = Vec::with_capacity(n);
    for (i, p) in pos.iter().enumerate() {
        let c = (
            (p[0].into() * scale).round_ties_even() as i64,
            (p[1].into() * scale).round_ties_even() as i64,
            (p[2].into() * scale).round_ties_even() as i64,
        );
        cell_of.push(c);
        let k = *index.entry(c).or_insert_with(|| {
            cells.push(c);
            first.push(i);
            cells.len() - 1
        });
        point_cell.push(k);
    }
    let nu = cells.len();
    let mut candidate = vec![false; nu];
    for (u, c) in cells.iter().enumerate() {
        'probe: for dx in -1..=1i64 {
            for dy in -1..=1i64 {
                for dz in -1..=1i64 {
                    if dx == 0 && dy == 0 && dz == 0 {
                        continue;
                    }
                    if index.contains_key(&(
                        c.0.saturating_add(dx),
                        c.1.saturating_add(dy),
                        c.2.saturating_add(dz),
                    )) {
                        candidate[u] = true;
                        break 'probe;
                    }
                }
            }
        }
    }
    let near = |a: [T; 3], b: [T; 3]| {
        let d = [
            a[0].into() - b[0].into(),
            a[1].into() - b[1].into(),
            a[2].into() - b[2].into(),
        ];
        d.iter().map(|x| x * x).sum::<f64>() < tol2
    };
    for (i, &u) in point_cell.iter().enumerate() {
        if i != first[u] && !candidate[u] && !near(pos[first[u]], pos[i]) {
            candidate[u] = true;
        }
    }
    // Lone cells first, in creation order: one vertex each.
    let mut vpos: Vec<[T; 3]> = Vec::new();
    let mut origin: Vec<i64> = Vec::new();
    let mut cell_vid = vec![-1i64; nu];
    let mut registry: CellMap<usize> = CellMap::default();
    for u in 0..nu {
        if !candidate[u] {
            cell_vid[u] = vpos.len() as i64;
            registry.insert(cells[u], vpos.len());
            vpos.push(pos[first[u]]);
            origin.push(first[u] as i64);
        }
    }
    let mut ids = vec![0i64; n];
    for i in 0..n {
        let u = point_cell[i];
        if !candidate[u] {
            ids[i] = cell_vid[u];
        }
    }
    let mut overflow = CellMap::<Vec<usize>>::default();
    // Candidate points, replayed in input order.
    for i in 0..n {
        let u = point_cell[i];
        if !candidate[u] {
            continue;
        }
        let k = cell_of[i];
        let p = pos[i];
        let in_cell = |cell: Cell| {
            let &first = registry.get(&cell)?;
            if near(vpos[first], p) {
                return Some(first);
            }
            overflow
                .get(&cell)?
                .iter()
                .copied()
                .find(|&v| near(vpos[v], p))
        };
        let mut hit = in_cell(k);
        if hit.is_none() {
            'probe: for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        if (dx, dy, dz) == (0, 0, 0) {
                            continue;
                        }
                        hit = in_cell((
                            k.0.saturating_add(dx),
                            k.1.saturating_add(dy),
                            k.2.saturating_add(dz),
                        ));
                        if hit.is_some() {
                            break 'probe;
                        }
                    }
                }
            }
        }
        let vid = hit.unwrap_or_else(|| {
            let v = vpos.len();
            vpos.push(p);
            origin.push(i as i64);
            if registry.contains_key(&k) {
                overflow.entry(k).or_default().push(v);
            } else {
                registry.insert(k, v);
            }
            v
        });
        ids[i] = vid as i64;
    }
    (vpos, ids, origin)
}
