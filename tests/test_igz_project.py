"""Projects share registry and IFC identity across independently loaded hosts."""
import pytest
from copy import deepcopy
from core import bim_registry
from built_core import project
from built_core.scene import Scene
from built_core.history import SetRegistryCommand
from formats import project as storage, igz


def test_project_roundtrip_sharing_and_undo(tmp_path):
    a, b = Scene(), Scene()
    path = tmp_path / 'project.builtproject'
    project.create(a, path, tmp_path / 'a.igz')
    project.attach(b, path, tmp_path / 'b.igz')
    value = bim_registry.get(a)
    value['project']['name'] = 'Shared'
    command = SetRegistryCommand(value)
    command.do(a)
    assert bim_registry.get(b)['project']['name'] == 'Shared'
    command.undo(a)
    assert 'name' not in bim_registry.get(b)['project']
    command.do(a)
    igz.save_scene(a, tmp_path / 'a.igz')
    restored = Scene()
    igz.load_into(restored, tmp_path / 'a.igz')
    assert bim_registry.get(restored)['project']['name'] == 'Shared'
    assert restored.plugin_data['ifc_identity'] == b.plugin_data['ifc_identity']
    assert storage.load(path)['files'][0]['path'] == 'a.igz'


def test_registry_writes_merge_and_conflicts_keep_ours(tmp_path):
    """docs/builtproject-format.md §4: entries only one side changed are
    merged; an entry both changed keeps the later writer's and warns."""
    a, b = Scene(), Scene()
    path = tmp_path / 'project.builtproject'
    project.create(a, path)
    project.attach(b, path)
    seen_by_b = bim_registry.get(b)
    mine = bim_registry.get(a)
    mine['systems']['ride'] = {'name': 'Ride', 'ifc_class': 'IfcSystem', 'description': ''}
    project.write_registry(a, mine)
    theirs = deepcopy(seen_by_b)
    theirs['project']['name'] = 'B'
    project.write_registry(b, theirs, base=seen_by_b)
    merged = bim_registry.get(a)
    assert merged['project']['name'] == 'B' and 'ride' in merged['systems']
    clash = bim_registry.get(a)
    clash['project']['name'] = 'A'
    project.write_registry(a, clash)
    later = deepcopy(seen_by_b)
    later['project']['name'] = 'C'
    with pytest.warns(RuntimeWarning, match='yours kept: project.name'):
        project.write_registry(b, later, base=seen_by_b)
    assert bim_registry.get(a)['project']['name'] == 'C'
    assert 'project.name' in b.project_warning


def test_undo_reverts_only_its_own_entry(tmp_path):
    a, b = Scene(), Scene()
    path = tmp_path / 'project.builtproject'
    project.create(a, path)
    project.attach(b, path)
    value = bim_registry.get(a)
    value['project']['name'] = 'Shared'
    command = SetRegistryCommand(value)
    command.do(a)
    other = bim_registry.get(b)
    other['storeys']['L1'] = {'elevation': 3.0}
    project.write_registry(b, other)
    command.undo(a)
    after = bim_registry.get(b)
    assert 'name' not in after['project'] and after['storeys'] == {'L1': {'elevation': 3.0}}


def test_export_project_guid(tmp_path):
    from built_core.group import Group
    from built_core import Vec3 as QVector3D
    from formats.ifc import save_ifc
    a, b = Scene(), Scene()
    path = tmp_path / 'shared.builtproject'
    project.create(a, path)
    project.attach(b, path)
    guid = storage.load(path)['ifc_identity']['project']
    for index, scene in enumerate((a, b)):
        group = Group(name='Wall')
        group.mesh.add_face([QVector3D(0, 0, 0), QVector3D(1, 0, 0), QVector3D(1, 0, 1)])
        group.ifc = {'class': 'IfcWall'}
        scene.groups.append(group)
        output = tmp_path / f'{index}.ifc'
        save_ifc(scene, output)
        assert "IFCPROJECT('" + guid + "'" in output.read_text()


def test_agent_links_and_project(tmp_path):
    from types import SimpleNamespace
    from core.agent_links import LinkTools
    from built_core.group import Group
    scene = Scene()
    src = Scene()
    src.groups = [Group(name='part')]
    source = tmp_path / 'source.igz'
    igz.save_scene(src, source)
    from built_core import links
    def place(path, at, select, include_nested):
        group = links.make_link(scene, path, select=select, include_nested=include_nested)
        scene.groups.append(group)
        return group
    window = SimpleNamespace(link_igz_path=place, _current_path=None, _relink_done=lambda text: None)
    agent = LinkTools()
    agent._viewport = SimpleNamespace(scene=scene, window=lambda: window)
    uid = agent._tool_link_document(str(source), {'uids': [src.groups[0].uid]})['uid']
    assert agent._tool_query_links()[0]['uid'] == uid
    assert agent._tool_reload_link(str(source))[0]['stable_uid_count'] == 1
    path = tmp_path / 'shared.builtproject'
    project.create(Scene(), path)
    agent._tool_set_project(str(path))
    assert agent._tool_query_project()['built_project'] == 1


def test_scratch_save_does_not_register_a_project_member(tmp_path):
    scene = Scene()
    manifest = tmp_path / "models.builtproject"
    project.create(scene, manifest, tmp_path / "host.built")
    original = manifest.read_bytes()
    igz.save_scene(scene, tmp_path / "scratch.built")
    assert manifest.read_bytes() == original
    igz.save_scene(scene, tmp_path / "new.built", register_member=True)
    assert {row["path"] for row in storage.load(manifest)["files"]} == {"host.built", "new.built"}
