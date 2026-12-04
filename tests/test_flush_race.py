# SPDX-License-Identifier: GPL-3.0-or-later
"""A document flush while another thread fills a suspect container.

Opening a composite fills plain dicts stored into tracked tables (suspects,
``built_core.doc_model``) on the open worker, while the window flushes the
document every frame. The flush kept a copy of what it sent with Python's
``copy.deepcopy``, which lets other threads run between its steps: the
worker grew the dict under it and the flush raised "dictionary changed size
during iteration". The copy is now taken without running Python code."""
import sys
import threading


def test_a_flush_never_fails_while_another_thread_fills_a_suspect():
    import built_core.doc_model as dm
    from built_core.scene import Scene
    scene = Scene()
    links = scene.plugin_data["links"] = {}      # stored into a tracked table and held: a suspect
    links["rows"] = {}
    stop = threading.Event()

    def fill():
        i = 0
        while not stop.is_set():
            rows = links["rows"]
            rows[f"k{i % 500}"] = {"n": i, "path": [i, i + 1]}
            if len(rows) > 400:
                rows.pop(next(iter(rows)))
            i += 1

    switch = sys.getswitchinterval()
    sys.setswitchinterval(1e-6)
    worker = threading.Thread(target=fill)
    worker.start()
    errors = []
    try:
        for _ in range(3000):
            try:
                dm.flush()
            except RuntimeError as e:      # before: ~2,900 of 3,000 flushes
                errors.append(repr(e))
    finally:
        stop.set()
        worker.join()
        sys.setswitchinterval(switch)
    assert errors == []
    # What the document holds is what Python sees once the filling stops.
    dm.flush()
    assert scene.plugin_data["links"]["rows"] == links["rows"]
