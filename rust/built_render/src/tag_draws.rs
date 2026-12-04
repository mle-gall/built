//! Change index prefixes in place. Expanded profile edges have two adjacent
//! normals: rebuild those records for the affected prototypes only, so newly
//! exposed boundaries take part in the same profile pass as other boundaries.
use super::tag_draws_topology::Topology;
use super::*;
use std::collections::HashMap;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::{Arc, Mutex};

fn upload_ranges(
    queue: &wgpu::Queue,
    buffer: &wgpu::Buffer,
    bytes: &[u8],
    mut ranges: Vec<Range<usize>>,
) {
    ranges.sort_unstable_by_key(|r| r.start);
    let mut pending: Option<Range<usize>> = None;
    for r in ranges.into_iter().filter(|r| !r.is_empty()) {
        if let Some(p) = pending.as_mut() {
            if r.start <= p.end + 128 {
                p.end = p.end.max(r.end);
                continue;
            }
            queue.write_buffer(buffer, p.start as u64, &bytes[p.clone()]);
        }
        pending = Some(r);
    }
    if let Some(p) = pending {
        queue.write_buffer(buffer, p.start as u64, &bytes[p]);
    }
}

struct Expansion<'a> {
    faces: &'a [u32],
    edges: &'a [u32],
    hidden: &'a [u32],
    records: Arc<Vec<u8>>,
}
type Expansions<'a> = Mutex<HashMap<(usize, usize, usize, usize), Expansion<'a>>>;

struct Draw<'a> {
    code: usize,
    face: &'a [u32],
    records: Arc<Vec<u8>>,
    hard: u32,
}

fn prepare<'a>(
    vertices: &[u8],
    indices: &'a [u32],
    draw: &[u32; 10],
    prototypes: usize,
    cached: Option<&Arc<Topology>>,
    shared: &Expansions<'a>,
) -> PyResult<Draw<'a>> {
    let invalid = || PyValueError::new_err("invalid tagged draw range");
    let [code, base, faces, nf, edges, hard, ne, ghost, ghosts, ng] = *draw;
    let (code, base) = (code as usize, base as usize);
    let (faces, nf, edges, hard, ne, ghost, ghosts, ng) = (
        faces as usize,
        nf as usize,
        edges as usize,
        hard as usize,
        ne as usize,
        ghost as usize,
        ghosts as usize,
        ng as usize,
    );
    if code >= prototypes
        || nf > faces
        || ne > hard
        || ng > ghosts
        || faces % 3 != 0
        || hard % 2 != 0
        || ghosts % 2 != 0
        || nf % 3 != 0
        || ne % 2 != 0
        || ng % 2 != 0
        || edges < base
        || ghost < base
    {
        return Err(invalid());
    }
    let face = indices.get(base..base + nf).ok_or_else(invalid)?;
    let edge = indices.get(edges..edges + ne).ok_or_else(invalid)?;
    let hidden = indices.get(ghost..ghost + ng).ok_or_else(invalid)?;
    if face.iter().any(|&i| i as usize >= faces) {
        return Err(invalid());
    }
    let n = (ghost + ghosts).max(edges + hard).max(base + faces) - base;
    let points = vertices
        .get(base * 28..(base + n) * 28)
        .ok_or_else(invalid)?;
    if edge.iter().chain(hidden).any(|&i| i as usize >= n) {
        return Err(invalid());
    }
    if !face
        .chunks_exact(3)
        .all(|t| t[0] % 3 == 0 && t[1] == t[0] + 1 && t[2] == t[0] + 2)
    {
        return Err(invalid());
    }
    for (stream, at, full) in [(edge, edges - base, hard), (hidden, ghost - base, ghosts)] {
        if !stream.chunks_exact(2).all(|e| {
            e[0] as usize >= at
                && (e[0] as usize) < at + full
                && (e[0] as usize - at) % 2 == 0
                && e[1] == e[0] + 1
        }) {
            return Err(invalid());
        }
    }
    // Geometry-equivalent paint variants often share their visibility
    // pattern too. Reuse an expansion only after comparing all three draws.
    let key = cached
        .filter(|t| Arc::strong_count(t) > 1)
        .map(|t| (Arc::as_ptr(t) as usize, nf, ne, ng));
    if let Some(key) = key {
        let map = shared.lock().unwrap();
        if let Some(reuse) = map
            .get(&key)
            .filter(|r| r.faces == face && r.edges == edge && r.hidden == hidden)
        {
            return Ok(Draw {
                code,
                face,
                records: reuse.records.clone(),
                hard: (ne * 3) as u32,
            });
        }
    }
    let built;
    let topology = match cached {
        Some(plan) if plan.valid_shape(faces, hard, ghosts) => plan.as_ref(),
        Some(_) => return Err(invalid()),
        None => {
            built = Topology::new(
                points,
                faces,
                edges - base..edges - base + hard,
                ghost - base..ghost - base + ghosts,
            );
            &built
        }
    };
    let records =
        Arc::new(topology.records(points, face, edge, hidden, edges - base, ghost - base));
    if let Some(key) = key {
        shared.lock().unwrap().insert(
            key,
            Expansion {
                faces: face,
                edges: edge,
                hidden,
                records: records.clone(),
            },
        );
    }
    Ok(Draw {
        code,
        face,
        records,
        hard: (ne * 3) as u32,
    })
}

pub(super) fn install(scene: &mut Scene, vertices: &[u8], draws: &[[u32; 10]]) -> PyResult<()> {
    let invalid = || PyValueError::new_err("invalid tagged prototype layout");
    use std::{collections::HashMap, hash::Hasher, sync::Arc};
    let mut shared: HashMap<_, Vec<(&[u8], Arc<Topology>)>> = HashMap::new();
    for &[code, base, faces, _, edges, hard, _, hidden, ghosts, _] in draws {
        if faces < 192 {
            continue;
        }
        let (base, faces, edges, hard, hidden, ghosts) = (
            base as usize,
            faces as usize,
            edges as usize,
            hard as usize,
            hidden as usize,
            ghosts as usize,
        );
        if code >= scene.p
            || edges < base
            || hidden < base
            || faces % 3 != 0
            || hard % 2 != 0
            || ghosts % 2 != 0
        {
            return Err(invalid());
        }
        let n = (base + faces).max(edges + hard).max(hidden + ghosts);
        let points = vertices.get(base * 28..n * 28).ok_or_else(invalid)?;
        let mut hash = edges::FastHash::default();
        for v in points.chunks_exact(28) {
            hash.write_u64(u64::from_le_bytes(v[..8].try_into().unwrap()));
            hash.write_u32(u32::from_le_bytes(v[8..12].try_into().unwrap()));
        }
        let candidates = shared
            .entry((
                hash.finish(),
                faces,
                edges - base,
                hard,
                hidden - base,
                ghosts,
            ))
            .or_default();
        let same = candidates.iter().find(|(old, _)| {
            old.chunks_exact(28)
                .zip(points.chunks_exact(28))
                .all(|(a, b)| a[..12] == b[..12])
        });
        let plan = if let Some((_, previous)) = same {
            previous.clone()
        } else {
            let made = Arc::new(Topology::new(
                points,
                faces,
                edges - base..edges - base + hard,
                hidden - base..hidden - base + ghosts,
            ));
            candidates.push((points, made.clone()));
            made
        };
        scene.tag_topology.insert(code as usize, plan);
    }
    Ok(())
}

pub(super) fn apply(
    renderer: &mut Renderer,
    vertices: &[u8],
    indices: &[u32],
    draws: &[[u32; 10]],
) -> PyResult<()> {
    let invalid = || PyValueError::new_err("invalid tagged draw range");
    let s = renderer.scene.as_mut().ok_or_else(invalid)?;
    let mut face_writes = Vec::new();
    let mut edge_writes = Vec::new();
    let old_len = s.edge_data.len();
    let mut memo_changes = HashSet::new();
    let prototypes = s.p as usize;
    // A prototype replaced since its last filter: patch the topology it had.
    for draw in draws {
        let code = draw[0] as usize;
        if s.tag_topology.contains_key(&code) {
            continue;
        }
        let Some(mut old) = s.tag_topology_replaced.remove(&code) else { continue };
        let [_, base, faces, _, edges, hard, _, ghost, ghosts, _] = (*draw).map(|v| v as usize);
        if edges < base || ghost < base || faces % 3 != 0 || hard % 2 != 0 || ghosts % 2 != 0 {
            continue;
        }
        let n = (ghost + ghosts).max(edges + hard).max(base + faces) - base;
        let Some(points) = vertices.get(base * 28..(base + n) * 28) else { continue };
        if let Some(topology) = std::sync::Arc::get_mut(&mut old) {
            if topology.update(points, faces, edges - base..edges - base + hard, ghost - base..ghost - base + ghosts) {
                s.tag_topology.insert(code, old);
            }
        }
    }
    let shared = Expansions::default();
    let build = |rows: &[[u32; 10]]| {
        rows.iter()
            .map(|draw| {
                prepare(
                    vertices,
                    indices,
                    draw,
                    prototypes,
                    s.tag_topology.get(&(draw[0] as usize)),
                    &shared,
                )
            })
            .collect::<PyResult<Vec<_>>>()
    };
    // Independent expansions run together. Batch by the amount of geometry,
    // so temporary edge records never duplicate a large model in full.
    let mut remaining = draws;
    while !remaining.is_empty() {
        let mut words = 0usize;
        let batch = remaining
            .iter()
            .take_while(|d| {
                let take = words < 262144;
                words += d[3] as usize + d[6] as usize;
                take
            })
            .count();
        let (current, next) = remaining.split_at(batch);
        remaining = next;
        let jobs = if words >= 65536 && batch >= 4 {
            std::thread::available_parallelism().map_or(1, |n| n.get().min(8))
        } else {
            1
        };
        let prepared = if jobs == 1 {
            vec![build(current)?]
        } else {
            std::thread::scope(|scope| {
                let jobs = current
                    .chunks(batch.div_ceil(jobs))
                    .map(|chunk| scope.spawn(move || build(chunk)))
                    .collect::<Vec<_>>();
                jobs.into_iter()
                    .map(|job| job.join().expect("edge range worker"))
                    .collect::<PyResult<Vec<_>>>()
            })?
        };
        for Draw {
            code,
            face,
            records,
            hard,
        } in prepared.into_iter().flatten()
        {
            let nf = face.len();
            let fc = &mut s.template_data[code * 20..][..20];
            let mut cmd: Command = bytemuck::pod_read_unaligned(fc);
            let dst = cmd.first as usize * 4;
            let range = dst..dst + nf * 4;
            let dst_ix = s.index_data.get_mut(range.clone()).ok_or_else(invalid)?;
            let bytes = bytemuck::cast_slice(face);
            if dst_ix != bytes {
                dst_ix.copy_from_slice(bytes);
                face_writes.push(range);
            }
            cmd.count = nf as u32;
            fc.copy_from_slice(bytemuck::bytes_of(&cmd));
            let ec = &mut s.template_data[(code + s.p as usize) * 20..][..20];
            let mut cmd: [u32; 5] = bytemuck::pod_read_unaligned(ec);
            let (offset, capacity) = s
                .tag_edge_slots
                .entry(code)
                .or_insert((cmd[2] as usize / 6 * 48, cmd[0] as usize / 6 * 48));
            if records.len() > *capacity {
                *offset = s.edge_data.len();
                *capacity = records.len().next_multiple_of(48);
                s.edge_data.resize(*offset + *capacity, 0);
            }
            let range = *offset..*offset + records.len();
            if s.edge_data[range.clone()] != **records {
                s.edge_data[range.clone()].copy_from_slice(&records);
                edge_writes.push(range);
            }
            cmd[0] = (records.len() / 48 * 6) as u32;
            cmd[2] = (*offset / 48 * 6) as u32;
            cmd[4] = hard;
            ec.copy_from_slice(bytemuck::bytes_of(&cmd));
            memo_changes.insert(code);
        }
    }
    // The filtered records replaced the expansion's on the GPU. The memo
    // still describes the prototype's geometry: keep it for the next edit,
    // which then uploads its records whole before filtering them again.
    for (code, memo) in s.edge_memos.iter_mut() {
        if memo_changes.contains(code) {
            memo.profiles_reordered = true;
        }
    }
    if s.edge_data.len() as u64 > s.edge_records.size() {
        s.edge_records = grown_buffer(
            &renderer.device,
            &renderer.queue,
            &s.edge_records,
            old_len,
            grown_capacity(s.edge_records.size() as usize, s.edge_data.len()),
            wgpu::BufferUsages::STORAGE,
        );
        s.edge_draw = bind(
            &renderer.device,
            &renderer.edge.get_bind_group_layout(0),
            &[
                &renderer.camera,
                &s.inst,
                &s.survivors,
                &s.edge_records,
                &s.viewpoints,
            ],
        );
        s.xray_edge_draw = bind(
            &renderer.device,
            &renderer.xray_edge.get_bind_group_layout(0),
            &[
                &renderer.camera,
                &s.inst,
                &s.survivors,
                &s.edge_records,
                &s.viewpoints,
            ],
        );
        s.profile_draw = bind(
            &renderer.device,
            &renderer.profile_top.get_bind_group_layout(0),
            &[
                &renderer.camera,
                &s.inst,
                &s.survivors,
                &s.edge_records,
                &s.viewpoints,
            ],
        );
        renderer.aa.bind_scene(
            &renderer.device,
            &renderer.camera,
            &s.inst,
            &s.survivors,
            &renderer.look.buffer,
            &s.edge_records,
            &s.viewpoints,
        );
    }
    upload_ranges(&renderer.queue, &s.index, &s.index_data, face_writes);
    upload_ranges(&renderer.queue, &s.edge_records, &s.edge_data, edge_writes);
    let quads = widest_edge_row(&s.template_data, s.p as usize);
    if quads as u64 * 24 > s.quad_index.size() {
        s.quad_index = buffer(
            &renderer.device,
            &quad_indices(quads),
            wgpu::BufferUsages::INDEX,
        );
    }
    for (dst, hard) in [(&s.template, false), (&s.hard_template, true)] {
        renderer
            .queue
            .write_buffer(dst, 0, &gpu_commands(&s.template_data, s.p as usize, hard));
    }
    renderer.sun.invalidate();
    renderer.pick_read = PickRead::DIRTY;
    renderer.scene_epoch += 1;
    Ok(())
}
