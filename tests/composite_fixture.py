# SPDX-License-Identifier: GPL-3.0-or-later
"""A synthetic composite project for the Project tree's linked files
(ui/tree-links, 2026-11-22): a host linking A.igz and B.igz, A linking
C.igz and D.igz. Every file has its own tag folders and tags, a structure
proposed from them (as «Propose structure from tags» does) and its own
placements: A has about ``big`` of them so slowness shows.

    python -m tests.composite_fixture OUTDIR [big]   # writes the four files
"""
from __future__ import annotations

from pathlib import Path


def _file(path, folders, tags, count, links_to=(), *, late=None, structured=True, hidden=()):
    """One .igz: ``folders`` {name: parent}, ``tags`` {tag: folder}, ``count``
    placements spread over the tags, ``links_to`` placed as linked files.
    ``late`` {tag: (folder, parent folder or None, placements)} are tags made
    after the structure was proposed (no filing node files by them), as a
    tag added to a structured file later is; ``hidden`` tags start hidden;
    ``structured=False`` proposes no structure."""
    from built_core import Matrix4 as QMatrix4x4, Vec3 as QVector3D
    from core import bim_registry
    from built_core import links, structure
    from built_core.group import Group
    from built_core.layers import Layer
    from built_core.mesh import Mesh
    from built_core.scene import Scene
    from formats import igz
    s = Scene()
    s.layer_folders = list(folders)
    for name, parent in folders.items():
        if parent:
            s.folder_parents[name] = parent
    for tag, folder in tags.items():
        s.layers.append(Layer(tag, folder=folder))
    names = list(tags)
    for i in range(count):
        m = Mesh()
        x, y = float(i % 200), float(i // 200)
        m.add_face([QVector3D(x, y, 0), QVector3D(x + .5, y, 0), QVector3D(x + .5, y + .5, 0),
                    QVector3D(x, y + .5, 0)])
        g = Group(m, f"{path.stem}-{i}")
        g.layer = names[i % len(names)]
        s.groups.append(g)
    for n, src in enumerate(links_to):
        comp = links.make_link(s, src, host_path=path)
        xf = QMatrix4x4()
        xf.translate(0, 300.0 * (n + 1), 0)
        comp.xform = xf
        s.groups.append(comp)
    if structured:
        registry = bim_registry.get(s)
        proposal = structure.bootstrap(s, registry)
        structure.apply_bootstrap(s, proposal).do(s)
    for tag, (folder, parent, placed) in (late or {}).items():
        if folder and folder not in s.layer_folders:
            s.layer_folders = list(s.layer_folders) + [folder]
            if parent:
                s.folder_parents[folder] = parent
        s.layers.append(Layer(tag, folder=folder))
        for i in range(placed):
            m = Mesh()
            m.add_face([QVector3D(-i, -5, 0), QVector3D(-i + .5, -5, 0), QVector3D(-i + .5, -4.5, 0)])
            g = Group(m, f"{tag} {i}")
            g.layer = tag
            s.groups.append(g)
    for layer in s.layers:
        if layer.key in hidden:
            layer.visible = False
    igz.save_scene(s, path)
    return path


#: Tags the ride file gets after its structure was proposed: names with
#: accents, an empty one, a hidden one, one in a nested folder of its own.
LATE_TAGS = {
    "Gabarit d'enveloppe dégagement": ("Ride", None, 3),
    "Enveloppe vide": ("Track", "Ride", 0),
    "Réservations cachées": ("Supports", "Ride", 2),
    "Zone été": ("Clearances", "Track", 1),
}


def build_huge(folder, *, files=4, placements=200_000, tags=2_000, depth=4, suffix=".igz"):
    """An owner-scale composite: a host linking ``files`` files with about
    ``placements`` placements and ``tags`` tags in all, tag folders ``depth``
    deep, the first file (the ride) structured with LATE_TAGS added after,
    the last one never structured. Returns {"host": path, "files": [...]}."""
    folder = Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    out = []
    per_file, per_tags = placements // files, tags // files
    for n in range(files):
        stem = "Ride" if n == 0 else f"Part{n}"
        tree = {}
        # A folder chain `depth` deep, fanned out so the tags spread over it.
        for top in range(4):
            parent = None
            for level in range(depth):
                name = f"{stem} {top}.{level}"
                tree[name] = parent
                parent = name
        leaves = [f for f in tree if f.endswith(f".{depth - 1}")] + list(tree)
        names = {f"{stem} tag {i:04}": leaves[i % len(leaves)] for i in range(per_tags)}
        if n == files - 1:
            # The last file keeps its tags at its top: a row with that many children.
            names = {f"{stem} tag {i:04}": None for i in range(tags)}
        if n == 0:
            tree.update({"Ride": None, "Track": "Ride", "Supports": "Ride"})
        out.append(_file(folder / f"{stem}{suffix}", tree, names, per_file,
                         late=LATE_TAGS if n == 0 else None,
                         structured=n != files - 1,
                         hidden={"Réservations cachées", f"{stem} tag 0001"}))
    host = _file(folder / f"Host{suffix}", {"Site works": None}, {"Paths": "Site works", "Fences": "Site works"},
                 50, links_to=out)
    return dict(host=host, files=out)


def build(folder, big=20000, *, suffix=".igz", scale=1.0):
    """Write C, D, B, A and the host into ``folder``; returns their paths.
    ``scale`` shrinks C, D and B (600, 900 and 3000 placements) for tests
    where their size is not the point."""
    folder = Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    n = lambda count: max(1, round(count * scale))  # noqa: E731
    c = _file(folder / f"C{suffix}", {"Stairs": None}, {"Flights": "Stairs", "Landings": "Stairs"}, n(600))
    d = _file(folder / f"D{suffix}", {"Facilities": None, "Rooms": "Facilities"},
              {"Toilets": "Rooms", "Kiosks": "Rooms", "Signs": "Facilities"}, n(900))
    b = _file(folder / f"B{suffix}", {"Building": None, "Levels": "Building"},
              {"Slabs": "Levels", "Walls": "Levels", "Site": "Building"}, n(3000))
    a = _file(folder / f"A{suffix}", {"Ride": None, "Track": "Ride", "Supports": "Ride"},
              {"Rails": "Track", "Ties": "Track", "Columns": "Supports", "Base plates": "Supports",
               "Fasteners": "Ride"}, big, links_to=(c, d))
    host = _file(folder / f"Host{suffix}", {"Site works": None}, {"Paths": "Site works", "Fences": "Site works"},
                 50, links_to=(a, b))
    return dict(host=host, a=a, b=b, c=c, d=d)


if __name__ == "__main__":
    import sys
    out = build(sys.argv[1], int(sys.argv[2]) if len(sys.argv) > 2 else 20000)
    print("\n".join(f"{k} {v}" for k, v in out.items()))
