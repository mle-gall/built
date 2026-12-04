# SPDX-License-Identifier: GPL-3.0-or-later
"""Disk identity, source coverage and source-column ownership across real loads."""
from concurrent.futures import ThreadPoolExecutor
import gc
import os
from threading import Barrier

import built_core
from built_core import links, Vec3
from built_core.group import Group
from built_core.scene import Scene
from formats import igz
import pytest


def source(path, monkeypatch):
    monkeypatch.setattr(igz, "_LARGE_DOCUMENT", 0)
    model = Scene()
    groups = []
    for i in range(3):
        part = Group(name=f"Member {i}")
        part.mesh.add_face([Vec3(), Vec3(i + 1, 0, 0), Vec3(0, 1, 0)])
        groups.append(part)
    model.groups = groups
    igz.save_scene(model, path)
    return [g.uid for g in groups]


def opened(path):
    model = Scene()
    igz.load_into(model, path)
    return model


def mount(path, uids=None):
    host = Scene()
    group = links.make_link(host, path, select={"uids": uids} if uids else None)
    host.groups.append(group)
    return host


def mounted(host):
    return built_core.link_definition(host.groups[0])[0]._document_lease


def test_concurrent_alias_opens_share_members(tmp_path, monkeypatch):
    path = tmp_path / "source.igz"
    source(path, monkeypatch)
    alias = tmp_path / "alias.igz"
    alias.symlink_to(path)
    inflated = []
    original = igz._read_geometry_native

    def track(reader, archive, path, payload, names, out):
        inflated.extend(names)
        return original(reader, archive, path, payload, names, out)

    monkeypatch.setattr(igz, "_read_geometry_native", track)
    barrier = Barrier(2)
    def load(p):
        barrier.wait()
        return opened(p)
    with ThreadPoolExecutor(2) as pool:
        a, b = pool.map(load, (path, alias))
    assert a._document_lease.document_id == b._document_lease.document_id
    assert a._document_lease.member_count >= 3
    assert len(set(inflated)) == len(inflated) == a._document_lease.member_count


def test_replace_and_hard_link_split_follow_the_editor(tmp_path, monkeypatch):
    path = tmp_path / "source.igz"
    source(path, monkeypatch)
    alias = tmp_path / "alias.igz"
    os.link(path, alias)
    editor = opened(path)
    host = mount(alias)
    identity = editor._document_lease.document_id
    assert mounted(host).document_id == identity
    replacement = tmp_path / "replacement.igz"
    source(replacement, monkeypatch)
    os.replace(replacement, path)
    reopened = opened(path)
    assert editor._document_lease.document_id == reopened._document_lease.document_id == identity
    assert mounted(host).document_id != identity
    assert opened(alias)._document_lease.document_id == mounted(host).document_id


def test_partial_promotion_and_failure(tmp_path, monkeypatch):
    path = tmp_path / "source.igz"
    ids = source(path, monkeypatch)
    host = mount(path, [ids[0]])
    lease = mounted(host)
    count = lease.member_count
    assert count == 1
    original = igz.igz_finish_scene
    def fail(*args, **kwargs):
        raise OSError("promotion interrupted")
    monkeypatch.setattr(igz, "igz_finish_scene", fail)
    with pytest.raises(OSError, match="promotion interrupted"):
        opened(path)
    assert lease.member_count == count
    assert len(host.groups[0].children[0].mesh.faces) == 1
    monkeypatch.setattr(igz, "igz_finish_scene", original)
    editor = opened(path)
    assert editor._document_lease.document_id == lease.document_id
    assert lease.member_count >= 3


def test_two_hosts_and_editor_retain_one_set_of_source_columns(tmp_path, monkeypatch):
    path = tmp_path / "source.igz"
    source(path, monkeypatch)
    decoded = []
    original = igz._read_geometry_members
    def capture(*args, **kwargs):
        result = original(*args, **kwargs)
        decoded.append(dict(result))
        return result
    monkeypatch.setattr(igz, "_read_geometry_members", capture)
    editor, first, second = opened(path), mount(path), mount(path)
    identity = editor._document_lease.document_id
    assert identity == mounted(first).document_id == mounted(second).document_id
    assert editor._document_lease.source is mounted(first).source is mounted(second).source
    a, b, c = decoded
    assert len(a) >= 3
    assert a.keys() == b.keys() == c.keys()
    for name in a:
        assert a[name] is b[name] is c[name] is mounted(second).source.member(name)
    del editor, first
    gc.collect()
    assert mounted(second).document_id == identity
    del second
    gc.collect()
    assert opened(path)._document_lease.document_id != identity


def test_atomic_replace_during_promotion_retries_one_coherent_revision(tmp_path, monkeypatch):
    path = tmp_path / "source.igz"
    ids = source(path, monkeypatch)
    host = mount(path, [ids[0]])
    replacement = tmp_path / "replacement.igz"
    expected = source(replacement, monkeypatch)
    original = igz.igz_finish_scene
    calls = []

    def replace_once(*args):
        if not calls:
            os.replace(replacement, path)
        calls.append(True)
        return original(*args)

    monkeypatch.setattr(igz, "igz_finish_scene", replace_once)
    editor = opened(path)
    assert len(calls) == 2
    assert [g.uid for g in editor.groups] == expected
    assert mounted(host).source is editor._document_lease.source
