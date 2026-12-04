# SPDX-License-Identifier: GPL-3.0-or-later
"""Consume the source transaction feed through real mounted definitions."""
import os

import pytest

from built_core import DocumentHistory, Vec3
from built_core.history import AddEdgeCommand, History
from built_core.scene import Scene
from formats import igz
from tests.test_mount_projections import mount, source
from tests.test_transactional_history import _ExplodesMidway


def cursor(wrapper):
    listener, = DocumentHistory.mount_changes(wrapper)
    accept(listener)
    return listener


def accept(listener):
    batch = listener.poll()
    assert batch["reload"]
    assert listener.accept_reload(batch["epoch"], batch["seq"])
    return batch


def edge(history, x=0):
    history.execute(AddEdgeCommand(Vec3(x, 2, 0), Vec3(x + 1, 2, 0)))
    assert not history.last_error


@pytest.fixture
def model(tmp_path):
    path = tmp_path / "source.built"
    scene = source(path)
    host = Scene()
    wrapper = mount(host, path)
    return path, History(scene), host, wrapper


def test_replay_and_coalesced_independent_frames(model):
    path, history, host, wrapper = model
    first = cursor(wrapper)
    other_host = Scene()
    second = cursor(mount(other_host, path))
    edge(history)
    added = first.poll()
    assert added["document_id"] == history.scene._document_lease.document_id
    assert added["mount_path"] == [wrapper.uid]
    assert any(domain == "edge" and definition and key
               for domain, definition, key in added["changes"])
    assert history.undo()
    removed = first.poll()
    assert removed["seq"] == added["seq"] + 1
    assert history.redo()
    restored = first.poll()
    assert restored["changes"] == added["changes"]
    batch = second.poll()
    assert batch["seq"] == restored["seq"]
    assert set(batch["changes"]) == set(added["changes"]) | set(removed["changes"])
    assert first.poll() is second.poll() is None


def test_failed_transaction_leaves_mount_at_previous_revision(model, tmp_path):
    _, history, host, wrapper = model
    listener = cursor(wrapper)
    history.error_log = str(tmp_path / "failure.log")
    history.execute(_ExplodesMidway())
    assert history.last_error and not history.scene.mesh.edges
    assert listener.poll() is None


def test_nested_host_receives_leaf_once_per_mount_path(model, tmp_path):
    _, history, middle, leaf = model
    path = tmp_path / "middle.built"
    igz.save_scene(middle, path)
    outer = Scene()
    wrapper = mount(outer, path)
    listeners = DocumentHistory.mount_changes(wrapper)
    assert sorted(c.mount_path for c in listeners) == [[wrapper.uid], [wrapper.uid, leaf.uid]]
    for listener in listeners:
        accept(listener)
    edge(history)
    batches = [b for c in listeners if (b := c.poll())]
    assert len(batches) == 1
    assert batches[0]["mount_path"] == [wrapper.uid, leaf.uid]
    assert batches[0]["document_id"] == history.scene._document_lease.document_id


def test_gap_and_late_subscriber_reconcile_at_current_revision(model):
    _, history, _, wrapper = model
    slow = cursor(wrapper)
    edge(history)
    for _ in range(129):
        assert history.undo() and history.redo()
    late, = DocumentHistory.mount_changes(wrapper)
    assert accept(slow) == accept(late)
    assert history.undo()
    assert slow.poll() == late.poll()


def test_stale_reload_and_retired_editor(model):
    path, history, _, wrapper = model
    listener, = DocumentHistory.mount_changes(wrapper)
    old = listener.poll()
    edge(history)
    assert not listener.accept_reload(old["epoch"], old["seq"])
    previous = accept(listener)
    current = source(path)
    new = listener.poll()
    assert new["epoch"] != previous["epoch"]
    assert new["document_id"] == previous["document_id"]
    assert not listener.accept_reload(previous["epoch"], previous["seq"])
    accept(listener)
    edge(history, 2)
    assert listener.poll() is None
    edge(History(current), 4)
    assert listener.poll()["seq"] == 1


def test_preset_revision_and_undo_name_source_key(model):
    from tests.test_live_presets import steel
    from tests.test_live_recipes import apply

    _, history, _, wrapper = model
    listener = cursor(wrapper)
    preset = steel()
    apply(history, "preset_update", rows=[preset])
    assert ("records", "presets", preset["uid"]) in listener.poll()["changes"]
    assert history.undo()
    assert ("records", "presets", preset["uid"]) in listener.poll()["changes"]


def test_material_removal_and_undo_preserve_material_uid(model):
    from built_core.element_ids import material_uid
    from built_core.materials import Material
    from built_core.protocol import commands

    _, history, _, wrapper = model
    mat = Material("Sample paint")
    history.scene.materials[mat.name] = mat
    uid = material_uid(mat)
    listener = cursor(wrapper)
    assert commands.run(history, "delete_material", name=mat.name)["ok"]
    removed = accept(listener)
    assert ("records", "material_uids", uid) in removed["changes"]
    assert history.undo()
    assert ("records", "material_uids", uid) in listener.poll()["changes"]


@pytest.mark.perf
@pytest.mark.skipif(not os.getenv("BUILT_PERF"), reason="release measurement")
@pytest.mark.parametrize("survey", [False, True])
def test_journal_cost(tmp_path, survey):
    import gc
    from statistics import median
    from time import perf_counter_ns
    from tests.test_library_huge_perf import large_document

    if survey:
        path = large_document(tmp_path, survey=True)
        scene = Scene()
        igz.load_into(scene, path)
        count = 1
    else:
        path = tmp_path / "study.built"
        scene = source(path)
        count = 1000
    history = History(scene)
    hosts = [Scene(), Scene()]
    listeners = [DocumentHistory.mount_changes(mount(host, path))[0] for host in hosts]
    for listener in listeners:
        accept(listener)
    gc.collect()
    execution_ns = poll_ns = 0
    for i in range(count):
        start = perf_counter_ns()
        if i == 0:
            edge(history)
        elif i % 2:
            assert history.undo()
        else:
            assert history.redo()
        committed = perf_counter_ns()
        batches = [listener.poll() for listener in listeners]
        poll_ns += perf_counter_ns() - committed
        execution_ns += committed - start
        assert all(b and b["changes"] and not b["reload"] for b in batches)

    # Isolate the incremental publish cost by replaying the identical recorded
    # feed step into private histories, with and without the mount journal.
    step = history.feed.last
    baseline, measured = DocumentHistory(), DocumentHistory()
    samples = []
    for _ in range(15):
        start = perf_counter_ns()
        for _ in range(1000):
            baseline.publish(step)
        middle = perf_counter_ns()
        for _ in range(1000):
            measured.publish(step, scene._document_lease)
        samples.append((perf_counter_ns() - middle - (middle - start)) / 1e6)
    print(f"{count} transactions, {execution_ns / 1e6:.3f} ms total, "
          f"{median(samples):.2f} µs added per publication, "
          f"{poll_ns / count / 1000:.2f} µs per pair of polls")
