//! The world box of a captured placement. Both ends of a move matter to
//! a sheet: the object can leave the crop as well as enter it.
use super::matrix;
use crate::doc::{self, Data, Key};
use glam::{DMat4, DVec3};

pub(super) struct Occurrence {
    pub key: Key,
    pub local: [DVec3; 2],
    pub world: DMat4,
    pub leaf: bool,
}

impl Occurrence {
    pub fn intersects(&self, world: DMat4, basis: &[[f64; 3]; 3], half: [f64; 2]) -> bool {
        let [lo, hi] = self.local;
        if !lo.is_finite() || !hi.is_finite() {
            return true;
        }
        let middle = world.transform_point3((lo + hi) * 0.5) - DVec3::from_array(basis[0]);
        let size = (hi - lo) * 0.5;
        let x = world.x_axis.truncate() * size.x;
        let y = world.y_axis.truncate() * size.y;
        let z = world.z_axis.truncate() * size.z;
        (0..2).all(|i| {
            let axis = DVec3::from_array(basis[i + 1]);
            middle.dot(axis).abs()
                <= half[i] + x.dot(axis).abs() + y.dot(axis).abs() + z.dot(axis).abs() + 1e-8
        })
    }

    pub fn touches(&self, root: Key, removed: bool, basis: &[[f64; 3]; 3], half: [f64; 2]) -> bool {
        if !self.leaf || self.intersects(self.world, basis, half) {
            return true;
        }
        if removed {
            return false;
        }
        self.current(root)
            .is_none_or(|m| self.intersects(m, basis, half))
    }

    pub fn world_box(&self, m: DMat4) -> [[f64; 3]; 2] {
        transform_box(self.local, m)
    }

    pub fn current(&self, root: Key) -> Option<DMat4> {
        if !self.leaf {
            return None;
        }
        world_matrix(self.key, root)
    }
}

/// Bounds of edited topology, including the faces incident on a moved vertex.
/// Old and new COW columns are both queried, so erase and undo retain a footprint.
pub(super) fn changed_box(
    store: &crate::store::Store,
    change: &pyo3::Bound<'_, pyo3::PyAny>,
) -> pyo3::PyResult<Option<[[f64; 3]; 2]>> {
    use crate::store::keys::Kind;
    use pyo3::prelude::*;
    let mut vertices = std::collections::HashSet::new();
    let mut edges = std::collections::HashSet::new();
    let mut faces = std::collections::HashSet::new();
    for field in ["created", "modified", "removed"] {
        let kinds = change.getattr(field)?;
        for (kind, name, slots) in [
            (Kind::Vertex, "vertex", &mut vertices),
            (Kind::Edge, "edge", &mut edges),
            (Kind::Face, "face", &mut faces),
        ] {
            for key in kinds.get_item(name)?.extract::<Vec<u128>>()? {
                slots.extend(store.slot(kind, key));
            }
        }
    }
    for key in change.getattr("moved")?.extract::<Vec<u128>>()? {
        vertices.extend(store.slot(Kind::Vertex, key));
    }
    for &v in &vertices {
        edges.extend(store.edges_at(v));
    }
    for e in edges {
        vertices.extend(*store.state.ends.get(e as usize));
        faces.extend(store.edge_faces(e));
    }
    for f in faces {
        vertices.extend(store.face_rings(f).into_iter().flatten());
    }
    let mut bounds: Option<[DVec3; 2]> = None;
    for v in vertices {
        let p = DVec3::from_array(*store.state.vpos.get(v as usize));
        let b = bounds.get_or_insert([p, p]);
        b[0] = b[0].min(p);
        b[1] = b[1].max(p);
    }
    Ok(bounds.map(|b| b.map(|p| p.to_array())))
}

pub(super) fn transform_box(local: [DVec3; 2], m: DMat4) -> [[f64; 3]; 2] {
    let [lo, hi] = local;
    let c = m.transform_point3((lo + hi) * 0.5);
    let h = (hi - lo) * 0.5;
    let r = m.x_axis.truncate().abs() * h.x
        + m.y_axis.truncate().abs() * h.y
        + m.z_axis.truncate().abs() * h.z;
    [(c - r).to_array(), (c + r).to_array()]
}
pub(super) fn world_matrix(mut key: Key, root: Key) -> Option<DMat4> {
    let d = doc::lock();

    let mut current = DMat4::IDENTITY;
    while key != root {
        let Some(node) = d.node(key) else { return None };
        let Data::Placement(p) = &node.data else {
            return None;
        };

        if let Some(m) = matrix(p) {
            current = m * current;
        }
        let [parent] = node.owners.as_slice() else {
            return None;
        };
        key = *parent;
    }
    Some(current)
}
