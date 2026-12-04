# SPDX-License-Identifier: GPL-3.0-or-later
"""File actions in a window with both an editor and a mounted occurrence."""
import os
import time

import built_core
import pytest
from built_core import links
from built_core.scene import Scene
from built_render import chrome_dialogs, shell_files
from formats import igz
from tests.test_mount_changes import cursor, edge


@pytest.fixture
def documents(native_host, tmp_path):
    win = native_host.window
    source = tmp_path / "source.built"
    igz.save_scene(Scene(), source)
    assert win.open_path(source)
    editor = win._doc
    host = win.new_document()
    win.link_igz_path(source, at=(0, 0, 0))
    assert shell_files.do_save(win, tmp_path / "host.built")
    win.activate_document(editor)
    return win, editor, host, source


def poll(host):
    return built_core.poll_mounted_sources(host.viewport.scene)


def occurrence(host):
    return links.linked_groups(host.viewport.scene)[0]


def test_save_source_preserves_journal_and_host_baseline(documents, monkeypatch):
    win, editor, host, source = documents
    edge(editor.viewport.history)
    assert win._doc_is_dirty(editor)
    poll(host)
    assert not win._doc_is_dirty(host)
    listener = cursor(occurrence(host))
    before = source.read_bytes()
    win.activate_document(host)
    assert win._on_save()
    assert source.read_bytes() == before and win._doc_is_dirty(editor)
    win.activate_document(editor)
    def unexpected_read(*args, **kwargs):
        pytest.fail("self-save opened or reloaded source geometry")
    monkeypatch.setattr(links, "reload", unexpected_read)
    monkeypatch.setattr(igz, "load_into", unexpected_read)
    assert win._on_save()
    assert listener.poll() is None
    assert built_core.link_state(host.viewport.scene, source) == "resolved"
    watcher = win._link_watcher()
    time.sleep(1.05)
    watcher.poll()
    time.sleep(.45)
    watcher.poll()
    assert not poll(host)
    assert not win._doc_is_dirty(editor)
    edge(editor.viewport.history, 5)
    assert listener.poll()["changes"]
    assert editor.viewport.history.undo()
    assert not win._doc_is_dirty(editor)
    assert editor.viewport.history.redo()
    assert win.close_document(host)
    assert win._doc_is_dirty(editor)


def test_discard_stages_disk_before_retiring_editor(documents, monkeypatch):
    win, editor, host, source = documents
    edge(editor.viewport.history)
    poll(host)
    monkeypatch.setattr(chrome_dialogs, "ask", lambda *a, **k: "discard")
    notices = []
    monkeypatch.setattr(chrome_dialogs, "notify", lambda *a, **k: notices.append(k))
    disk = source.read_bytes()
    source.unlink()
    assert not win.close_document(editor)
    assert win._doc is editor and win._doc_is_dirty(editor)
    assert notices[-1]["action_label"] == "Save As…"
    assert callable(notices[-1]["action"])
    source.write_bytes(disk)
    assert win.close_document(editor)
    poll(host)
    assert not occurrence(host).mesh.edges
    assert not win._doc_is_dirty(host)


@pytest.mark.parametrize("answer", ["reload", "keep"])
def test_external_version_is_resolved_once(documents, monkeypatch, answer):
    win, editor, host, source = documents
    edge(editor.viewport.history)
    calls = []
    monkeypatch.setattr(chrome_dialogs, "ask", lambda *a, **k: calls.append(a[1]) or answer)
    monkeypatch.setattr(chrome_dialogs, "ask_later", lambda w, title, text, buttons, done, **kw: (calls.append(title), done(answer)))
    igz.save_scene(Scene(), source)
    watcher = win._link_watcher()
    deadline = time.monotonic() + 4
    while not calls and time.monotonic() < deadline:
        watcher.poll()
        time.sleep(0.03)
    assert len(calls) == 1
    assert win._doc_is_dirty(editor) == (answer == "keep")
    assert bool(editor.viewport.scene.mesh.edges) == (answer == "keep")
    assert not win._doc_is_dirty(host)
    if answer == "keep":
        igz.save_scene(Scene(), source)
        assert win._on_save()
        assert len(calls) == 2


def test_save_as_keeps_mount_on_old_locator(documents, tmp_path):
    win, editor, host, source = documents
    old = editor.viewport.scene._document_lease.document_id
    edge(editor.viewport.history)
    poll(host)
    destination = tmp_path / "copy.built"
    assert shell_files.do_save(win, destination)
    assert editor.viewport.scene._document_lease.document_id != old
    poll(host)
    assert links.sources(host.viewport.scene) == [str(source)]
    assert not occurrence(host).mesh.edges
    assert not win._doc_is_dirty(host)


def test_cancel_after_window_close_confirmation_preserves_edits(documents, monkeypatch):
    win, editor, host, _ = documents
    edge(editor.viewport.history)
    monkeypatch.setattr(chrome_dialogs, "ask", lambda *a, **k: "discard")
    assert win._host.confirm_window_close()
    win._host.cancel_window_close()
    assert win._doc_is_dirty(editor)
    assert editor.viewport.history.undo()
    assert not win._doc_is_dirty(editor)


def test_save_racing_replacement_leaves_external_file_intact(documents, monkeypatch):
    win, editor, _, source = documents
    edge(editor.viewport.history)
    original = igz._write_container
    replacement = b"external revision"
    def replace_before_commit(path, *args, **kwargs):
        source.write_bytes(replacement)
        return original(path, *args, **kwargs)
    monkeypatch.setattr(igz, "_write_container", replace_before_commit)
    monkeypatch.setattr(chrome_dialogs, "save_failed", lambda *a: None)
    assert not win._on_save()
    assert source.read_bytes() == replacement
    assert win._doc_is_dirty(editor)

def test_open_hard_link_activates_existing_editor(documents, tmp_path):
    win, editor, host, source = documents
    alias = tmp_path / "alias.built"
    os.link(source, alias)
    win.activate_document(host)
    assert win.open_path(alias)
    assert win._doc is editor and len(win.documents()) == 2
