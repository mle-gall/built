"""Built v1 precision through the store, both archive readers and recovery."""
from built_core import store_views
import json
import zipfile

import numpy as np
import pytest

from core import _native
from built_core import store_mesh
from built_core.group import Group
from built_core.scene import Scene
from formats import built, igz
from built_core import snapshot_steps, store_views

POINTS = np.array([[650000.01, 6860000.02, 0], [650000.02, 6860001.02, 0]])


def precise_scene():
    from unittest.mock import patch
    if _native.available() is None:
        pytest.skip("native store unavailable")
    scene = Scene()
    empty = np.empty(0, dtype=np.int64)
    src = dict(pos=POINTS, edges=[[0, 1]], flags=None, counts=empty,
               sizes=empty, rings=empty)
    with patch.object(_native, "native", _native.available()):
        store, table = store_views.store_from_source(src, precise=True)
    store_views.become_store(scene.mesh, store, table)
    return scene


def manifest(path):
    with zipfile.ZipFile(path) as archive:
        return json.loads(archive.read("document.json"))


@pytest.mark.parametrize("engine", [False, True])
def test_precise_scene(tmp_path, monkeypatch, engine):
    scene = precise_scene()
    matrix = np.eye(4).flatten()
    matrix[12:15] = POINTS[0]
    group = Group()
    group.xform = built.placement(matrix)
    scene.groups.append(group)
    path = tmp_path / "site.built"
    igz.save_scene(scene, path)
    monkeypatch.setattr(_native, "native", _native.available() if engine else None)
    monkeypatch.setattr(igz, "_NATIVE_JSON_MIN", 0)
    data = manifest(path)
    assert data["built_format"] == 2 and "igz_format" not in data
    assert data["scene"]["geom"]["arrays"]["pos"][0] == "<f8"
    with zipfile.ZipFile(path) as z:
        members = igz._read_geometry_members(z, path, data["scene"], built_format=True)
        assert bool(members.checked) == engine
    restored = Scene()
    igz.load_into(restored, path)
    np.testing.assert_array_equal([built.position(v) for v in restored.mesh.vertices], POINTS)
    np.testing.assert_array_equal(built.placement_values(restored.groups[0].xform), matrix)
    # Recovery goes through a detached snapshot and a background serializer.
    steps = snapshot_steps(restored)
    with pytest.raises(StopIteration) as result:
        while True:
            next(steps)
    slot = tmp_path / "autosave.built"
    igz.write_prepared(result.value.value, slot, background=True)
    recovered = Scene()
    igz.load_into(recovered, slot)
    np.testing.assert_array_equal([built.position(v) for v in recovered.mesh.vertices], POINTS)


def test_export_warns_once_before_replacing(tmp_path):
    scene = precise_scene()
    path = tmp_path / "copy.igz"
    assert igz.export_igz(scene, path, lambda mm: False) is None
    assert not path.exists()
    warnings = []
    igz.export_igz(scene, path, lambda mm: warnings.append(mm) or True)
    rounded = POINTS.astype("f").astype("d")
    assert warnings == pytest.approx([np.linalg.norm(POINTS - rounded, axis=1).max() * 1000])
    data = manifest(path)
    assert data["igz_format"] == 3
    assert data["scene"]["geom"]["arrays"]["pos"][0] == "<f4"
    reopened = Scene()
    igz.load_into(reopened, path)
    np.testing.assert_array_equal([built.position(v) for v in reopened.mesh.vertices], rounded)


@pytest.mark.parametrize("marker", [{"igz_format": 3}, {"built_format": 3},
                                    {"built_format": 1, "igz_format": 3}])
def test_f64_is_scoped_to_built_v1(tmp_path, marker):
    path = tmp_path / "input.built"
    igz.save_scene(precise_scene(), path)
    with zipfile.ZipFile(path) as z:
        members = {name: z.read(name) for name in z.namelist()}
    data = json.loads(members["document.json"])
    del data["built_format"]
    data.update(marker)
    members["document.json"] = json.dumps(data)
    path = path.with_suffix(".igz")
    with zipfile.ZipFile(path, "w") as z:
        for name, value in members.items():
            z.writestr(name, value)
    with pytest.raises(ValueError):
        igz.load_into(Scene(), path)


def test_export_includes_placement_rounding_and_scale(tmp_path):
    scene = precise_scene()
    group = Group(scene.mesh)
    matrix = np.diag([2., 1., 1., 1.]).T.flatten()
    matrix[12] = 650000.01
    group.xform = built.placement(matrix)
    scene = Scene()
    scene.groups.append(group)
    warnings = []
    igz.export_igz(scene, tmp_path / "copy.igz", lambda mm: warnings.append(mm) or True)
    rounded = POINTS.astype("f").astype("d")
    delta = (POINTS - rounded) * [2, 1, 1]
    delta[:, 0] += matrix[12] - float(np.float32(matrix[12]))
    assert warnings == pytest.approx([np.linalg.norm(delta, axis=1).max() * 1000])


def test_python_reader_handles_distinct_points_in_one_float32_cell(tmp_path, monkeypatch):
    monkeypatch.setattr(_native, "native", None)
    monkeypatch.setenv("BUILT_RUST", "0")
    points = np.array([[650000.01, 6860000.02, 0], [650000.02, 6860000.02, 0]], dtype="<f8")
    assert np.array_equal(*points.astype("<f4"))
    # A minimal independently constructed archive, usable without the engine.
    arrays = {
        "pos": ["<f8", [2, 3], 0], "edges": ["<i4", [1, 2], 48],
        "edge_flags": ["|u1", [1], 56],
        **{key: ["<i4", [0], 64] for key in ("rings", "ring_sizes", "ring_counts", "face_attr")},
    }
    path = tmp_path / "fixture.built"
    member = "geom/0.bin"
    data = {"built_format": 1, "scene": {"geom": {"member": member, "arrays": arrays}}}
    with zipfile.ZipFile(path, "w") as archive:
        archive.writestr("document.json", json.dumps(data))
        archive.writestr(member, points.tobytes() + np.array([0, 1], dtype="<i4").tobytes() + bytes(8))
    scene = Scene()
    igz.load_into(scene, path)
    assert len(scene.mesh.edges) == 1
    np.testing.assert_array_equal([built.position(v) for v in scene.mesh.vertices], points)
    saved = tmp_path / "roundtrip.built"
    igz.save_scene(scene, saved)
    assert manifest(saved)["scene"]["geom"]["arrays"]["pos"][0] == "<f8"


def write_indexed_fixture(path, points, edges):
    marker = {"igz_format": 3} if path.suffix == ".igz" else {"built_format": 1}
    offset = points.nbytes + edges.nbytes
    arrays = {"pos": [points.dtype.str, list(points.shape), 0],
              "edges": ["<i4", list(edges.shape), points.nbytes],
              "edge_flags": ["|u1", [len(edges)], offset]}
    for key in ("rings", "ring_sizes", "ring_counts", "face_attr"):
        arrays[key] = ["<i4", [0], offset + len(edges)]
    member = "geom/0.bin"
    document = {**marker, "scene": {"geom": {"member": member, "arrays": arrays}}}
    with zipfile.ZipFile(path, "w") as archive:
        archive.writestr("document.json", json.dumps(document))
        archive.writestr(member, points.tobytes() + edges.tobytes() + bytes(len(edges)))


@pytest.mark.parametrize("dtype,extension", [("<f4", ".igz"), ("<f8", ".built")])
@pytest.mark.parametrize("materialize", [False, True])
def test_open_and_save_preserve_indexed_vertices(tmp_path, dtype, extension, materialize):
    points = np.array([[0, -0.0, 0], [0.00002, 0, 0], [0.0001, 0, 0]], dtype=dtype)
    edges = np.array([[2, 1], [1, 0]], dtype="<i4")
    path = tmp_path / ("fixture" + extension)
    write_indexed_fixture(path, points, edges)
    scene = Scene()
    igz.load_into(scene, path)
    assert scene.load_repairs == 0
    if materialize:
        assert len(scene.mesh.vertices) == 3
    saved = tmp_path / ("roundtrip" + extension)
    igz.save_scene(scene, saved)
    with zipfile.ZipFile(saved) as archive:
        meta = manifest(saved)["scene"]["geom"]
        blob = archive.read(meta["member"])
        for name, expected in (("pos", points), ("edges", edges)):
            width, shape, start = meta["arrays"][name]
            assert shape == list(expected.shape)
            assert np.dtype(width) == expected.dtype
            assert blob[start:start + expected.nbytes] == expected.tobytes()


def test_nonfinite_and_invalid_edges_report_repairs(tmp_path):
    points = np.array([[0., 0, 0], [0.00002, 0, 0], [float("nan"), 1, 0]], dtype="<f8")
    edges = np.array([[0, 1], [1, 0], [1, 1], [1, 2]], dtype="<i4")
    src = tmp_path / "damaged.built"
    write_indexed_fixture(src, points, edges)
    scene = Scene()
    igz.load_into(scene, src)
    assert scene.load_repairs == 4  # one position, one incident edge, a duplicate and a self-edge
    assert len(scene.mesh.vertices) == 2 and len(scene.mesh.edges) == 1
    igz.save_scene(scene, tmp_path / "repaired.built")


def test_coincident_vertices_with_separate_indices_survive(tmp_path):
    points = np.array([[0., 0, 0], [0., 0, 0], [1., 0, 0]], dtype="<f8")
    edges = np.array([[0, 2], [1, 2]], dtype="<i4")
    src = tmp_path / "shells.built"
    write_indexed_fixture(src, points, edges)
    scene = Scene()
    igz.load_into(scene, src)
    assert scene.load_repairs == 0
    assert len(scene.mesh.vertices) == 3 and len(scene.mesh.edges) == 2


@pytest.mark.parametrize("gap,count", [(0.00002, 3), (0.00005, 4), (0.0001, 4)])
def test_drawn_line_endpoint_weld(gap, count):
    from built_core import Vec3
    mesh = Scene().mesh
    mesh.add_edge(Vec3(0, 0, 0), Vec3(1, 0, 0))
    mesh.add_edge(Vec3(gap, 0, 0), Vec3(0, 1, 0))
    assert len(mesh.vertices) == count


@pytest.mark.parametrize("precise", [False, True])
def test_native_point_columns_match_reference_and_world_displacement(precise, monkeypatch):
    from types import SimpleNamespace
    from built_core import document_native_io as native_io

    if not hasattr(native_io(), "igz_points"):
        pytest.skip("native point codec unavailable")
    rng = np.random.default_rng(852)
    world = np.eye(4)
    world[:3, :] = rng.uniform(-170, 170, (3, 4))
    transforms = [(np.eye(4), np.eye(4)), (world, world.astype("f").astype("d"))]
    points = rng.normal(size=(20000, 3)) * [500000, 2000, 0.1]
    for coords in (points.astype("f"), points, points.astype("f").astype("d")):
        results = []
        for mode in ("0", "1"):
            monkeypatch.setenv("BUILT_RUST_IO", mode)
            sink = SimpleNamespace(built=precise, compatibility=not precise,
                                   current_placements=transforms, displacement_mm=0.0)
            encoded = built.point_array(coords, sink)
            results.append((encoded, sink.displacement_mm))
        (old, before), (new, after) = results
        assert old.dtype == new.dtype
        assert old.tobytes() == new.tobytes()
        assert after == pytest.approx(before, rel=1e-13)


def test_legacy_coordinate_records_reuse_only_identical_endpoints(tmp_path):
    a, b, c = [0., 0, 0], [0.00002, 0, 0], [0.0001, 0, 0]
    src = tmp_path / "legacy.igz"
    with zipfile.ZipFile(src, "w") as archive:
        archive.writestr("document.json", json.dumps({
            "scene": {"edges": [{"a": a, "b": b}, {"a": b, "b": c}], "faces": []}
        }))
    scene = Scene()
    igz.load_into(scene, src)
    assert scene.load_repairs == 0
    assert len(scene.mesh.edges) == 2
    assert [v.position_tuple() for v in scene.mesh.vertices] == list(map(tuple, [a, b, c]))


def test_edit_lookup_keeps_source_vertices_after_undo(tmp_path):
    points = np.array([[0., 0, 0], [1e-5, 0, 0], [1., 0, 0]], dtype="<f8")
    src = tmp_path / "near.built"
    write_indexed_fixture(src, points, np.array([[0, 2], [1, 2]], dtype="<i4"))
    scene = Scene()
    igz.load_into(scene, src)
    mesh = scene.mesh
    first, second, _ = mesh.vertices
    snap = mesh.capture_state()
    mesh.add_edge((4.,0,0), (5.,0,0))
    mesh.restore_state(snap)
    assert mesh.vertex_at(points[0]) == first
    assert mesh.vertex_at(points[1]) == second


def test_populated_bulk_checks_distance_in_an_isolated_cell():
    mesh = Scene().mesh
    mesh.add_edge((1., 0, 0), (2., 0, 0))
    p = 0.000012
    points = np.array([[-p,-p,-p], [p,p,p]])
    _, ids = mesh.bulk_weld(points)
    assert ids[0] != ids[1]
