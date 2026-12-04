// SPDX-License-Identifier: GPL-3.0-or-later
//! Exact selection bounds in the link's axes. A mounted geometry receipt
//! replaces a mesh at an existing placement, preserving its world transform.
use super::*;
use glam::{DMat4, DVec3};
use numpy::PyReadonlyArray2;
use std::collections::HashMap;

struct Part {
    world: DMat4,
    low: DVec3,
    high: DVec3,
}

impl Part {
    fn measure(&mut self, group: &Obj<'_>, axes: &[DVec3; 3]) -> PyResult<()> {
        self.low = DVec3::splat(f64::INFINITY);
        self.high = DVec3::splat(f64::NEG_INFINITY);
        let points = group
            .py()
            .import("built_core.group")?
            .call_method1("_local_points", (group.getattr("mesh")?,))?;
        if !points.is_none() {
            let array: PyReadonlyArray2<'_, f64> = points.extract()?;
            for row in array.as_array().rows() {
                let p = self
                    .world
                    .transform_point3(DVec3::new(row[0], row[1], row[2]));
                let q = DVec3::from_array(axes.map(|axis| axis.dot(p)));
                self.low = self.low.min(q);
                self.high = self.high.max(q);
            }
        }
        Ok(())
    }
}

#[pyclass]
struct Outline {
    version: u64,
    axes: [DVec3; 3],
    parts: HashMap<usize, Vec<Part>>,
}

pub(super) fn corners<'py>(view: &Obj<'py>, group: &Obj<'py>) -> PyResult<Option<Obj<'py>>> {
    let py = view.py();
    let scene = view.getattr("scene")?;
    let Some(mounts) = scene.getattr_opt("_resident_mounts")? else {
        return Ok(None);
    };
    if !mounts.get_item(1)?.contains(group)? {
        return Ok(None);
    }
    let lib = py.import("built_core.group")?;
    let frame = lib.call_method1("group_frame", (group,))?;
    if frame.is_none() {
        return Ok(None);
    }
    let version = scene.getattr("display_version")?.extract::<u64>()?;
    let mut cached = None;
    if let Some(old) = view.getattr_opt("_linked_outline")? {
        if old.get_item(0)?.is(group) {
            let outline = old.get_item(1)?.cast_into::<Outline>()?;
            let mut state = outline.borrow_mut();
            if state.version != version {
                if let Some(receipt) = scene.getattr_opt("_link_mesh_changes")? {
                    let swaps = receipt.get_item(2)?;
                    if !swaps.is_none()
                        && receipt.get_item(0)?.eq(state.version)?
                        && receipt.get_item(1)?.eq(version)?
                    {
                        let axes = state.axes;
                        for item in swaps.try_iter()? {
                            let changed = item?.get_item(0)?;
                            if let Some(placements) = state.parts.get_mut(&(changed.as_ptr() as usize)) {
                                for part in placements { part.measure(&changed, &axes)?; }
                            }
                        }
                        state.version = version;
                    }
                }
            }
            if state.version == version {
                drop(state);
                cached = Some(outline);
            }
        }
    }
    let directions = lib.call_method1("frame_axes", (frame,))?;
    let directions = [
        directions.get_item(1)?,
        directions.get_item(2)?,
        directions.get_item(3)?,
    ];
    let outline = if let Some(cached) = cached {
        cached
    } else {
        let mut axes = [DVec3::ZERO; 3];
        for (i, d) in directions.iter().enumerate() {
            axes[i] = DVec3::from_array(d.call_method0("toTuple")?.extract()?);
        }
        let mut parts = HashMap::new();
        for row in py
            .import("built_core")?
            .call_method1("group_model_placements", (group,))?
            .try_iter()?
        {
            let row = row?;
            let group = row.get_item(0)?;
            let transform = row.get_item(1)?;
            let world = if transform.is_none() {
                DMat4::IDENTITY
            } else {
                DMat4::from_cols_array(&transform.call_method0("ravel")?.extract()?)
            };
            let mut part = Part {
                world,
                low: DVec3::ZERO,
                high: DVec3::ZERO,
            };
            part.measure(&group, &axes)?;
            parts.entry(group.as_ptr() as usize).or_insert_with(Vec::new).push(part);
        }
        let outline = Bound::new(
            py,
            Outline {
                version,
                axes,
                parts,
            },
        )?;
        view.setattr("_linked_outline", (group, &outline))?;
        outline
    };
    let state = outline.borrow();
    let mut lo = DVec3::splat(f64::INFINITY);
    let mut hi = DVec3::splat(f64::NEG_INFINITY);
    for part in state.parts.values().flatten() {
        lo = lo.min(part.low);
        hi = hi.max(part.high);
    }
    if lo.x == f64::INFINITY {
        lo = DVec3::ZERO;
        hi = DVec3::ZERO;
    }
    Ok(Some(lib.call_method1(
        "oriented_box_corners",
        (directions, lo.to_array(), hi.to_array()),
    )?))
}
