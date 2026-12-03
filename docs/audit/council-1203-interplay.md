# Council review 2026-12-03: interplay

Lens: features used together, and whether a result survives undo, save,
reopen and IFC export. Covers the merges from `49c2b0790` to `c2c5a6c81`
(driven edits, cut profiles, parametric components and components-2, repeat
refs, junction faces, drawn faces, hosting-2). fix/no-weld-on-load is out of
scope.

How it was checked:

- **Engine scripts.** Small models where features meet, built with the
  same verbs the tools send. Each script walks undo to empty and redo,
  saves, reopens and saves again (byte compare), exports IFC, and reads
  `quantities_csv` and `junction_schedules`. Scripts:
  `frames-council-interplay/scripts/e*.py`.
- **Window sessions.** Script mode, 1600 × 1000, a fresh profile. The
  starting models were built with protocol verbs, stated per row
  (`frames-council-interplay/scripts/mk_*.py`, steps in
  `frames-council-interplay/steps/`). Every action that a row reports was
  done in the window: the Library's Place, hovering and clicking, the
  inspector's Swap component…, and the tree's views.
- **Lived-in files.** A model saved by the engine built from `49c2b0790`
  (`scripts/gen_old.py`), opened on this main (`scripts/open_new.py`).

Sizes: S under a day, M one to two days, L more. *Confirmed* means seen in
the window or in a script I ran. *Suspected* applies only to a cause I
found by reading code.

## Findings

| # | Where | What's wrong | General concept | Who else needs it | Smallest general change | Size | Decision |
|---|---|---|---|---|---|---|---|
| I1 | `core/record.py:152` (`fills requires an opening GUID on a door or window`), `formats/ifc/export.py` (a fatal record message drops the element) | **Every hosted copy that cuts an opening, other than a door or a window, is missing from the IFC.** A socket box, grille, junction box, panel or sleeve that hosting-2 lets cut an opening (or a recess) gets `fills` on its record. The validator only accepts `fills` on IfcDoor and IfcWindow, so the export drops the element. Only the opening and `IfcRelVoidsElement` remain, with no `IfcRelFillsElement`. The export report says so, but in words about a rule the app itself broke. The schedule (`quantities_csv`) still lists the copy, so schedule and IFC disagree. In the load model, 300 socket boxes gave 225 openings and **0** IfcOutlet. *Confirmed*: `scripts/e8_ifc_classes.py` (IfcOutlet, IfcElectricDistributionBoard, IfcAirTerminal, IfcJunctionBox, IfcBuildingElementProxy, IfcFurniture: 1 of 2 exported, 0 fills; IfcDoor: 2 of 2, 1 fill), `scripts/e8c.py` (report text), `scripts/e7_load.py`. `test_a_recess_cuts_…_exports_as_a_recess` checks `.RECESS.` only, so it passes. | **A fill is any element in an opening** (IFC4 `IfcRelFillsElement.RelatedBuildingElement` is an IfcElement) | MEP terminals and boxes in walls, slab sleeves, roof vents, access panels, recessed luminaires, any pack component with a hosted role | accept `fills` on any element class that is not spatial or a feature. Add to the hosting tests: the copy is exported, and `IfcRelFillsElement` names it | S | no |
| I2 | `tools/record_queries.rs:714` (the host must be in `scene.groups`); `hosted_openings.rs:476-486` (`resolve_occurrence([uid])` with a bare uid); `hosted_openings.rs:19,178` (the message) | **Only top-level elements can host.** A wall inside any group (a storey, a module, a Repeat copy) cannot host. The place tool shows no preview over it (`i04-place-window-wall-in-group-no-preview.png`). A click says *"Opening overlaps another opening or the host's edge."* (`i05-click-wall-in-group-wrong-reason.png`), but the wall has no opening and the point is mid-face. The same top-level wall takes the window (`i03`, `i06`). In the engine, a fitting on a beam that is copy k of a Repeat, or a socket box on copy k of a repeated wall panel, is refused with *The host is unavailable* (`scripts/e1_host_on_repeat_copy.py`, `e1b.py`). If wall and window are grouped *after* placing: moving the group or the wall keeps the window linked. Moving the window by hand moves it but leaves the opening where it was, and the junction stays *ok*: `update` finds no host and returns silently (`scripts/e9c.py`; docs/components.md §2a says the cut is re-cut where it lands). *Confirmed* (window + scripts). Starting state by verbs: two walls, one grouped into *Module* (`scripts/mk_nested.py`). | **A host is an occurrence**, addressed the way repeat-refs addresses copy k (`repeat::copies::address`, `occurrence_path`), not a top-level uid | walls in storey or module groups, a Repeat of wall panels each with its window, hangers on a repeated joist, brackets on repeated columns, a linked file's walls | the host pick reads the innermost picked placement. `wall_host` stores the host's path, or an address when it is a Repeat copy. `update`, `hosted_link` and `sync_poses` resolve it. When the host cannot be resolved, say why, never *overlaps* | L | no |
| I3 | `live/component.rs:761-764` (an existing class is kept), `:777-793` (old psets merged, not replaced), `:1620-1680` `component_swap` (`set_host_role` updates the role, not `wall_host.symbol`), `rehost` `:804-844` (re-cuts only on a changed outline) | **Swap component keeps what the old item gave.** In the window, a hosted Window swapped to the Door single leaf still reads *Kind Window* and *Hosted detail Window opening*. The door is 1400 × 1800 (carried and clamped), it overruns the 1500 × 1200 opening, and the junction is *1 to fix* (`i07-swap-choices.png`, `i08-after-swap-kind-window-detail-window.png`, `i09-after-swap-front-door-over-opening.png`, `i10-after-swap-junction-to-fix.png`). The other way round in the engine, door → window: the class stays IfcDoor, `Pset_DoorCommon` stays beside `Pset_WindowCommon`, and the plan symbol stays *swing*. The detail stays *Door opening*, with its lining, frame and lintel. The IFC writes an IfcDoor and an IfcDoorType, and the schedule counts a door (`scripts/e3c.py`, `scripts/e10_schedules.py`). A recessed box swapped to a deeper item keeps the old 50 mm recess though `hosted.depth` is now 100 (`scripts/e3b.py`). Swapped to an item with no hosted role, the copy loses `host_role` but keeps the cut, and the junction stays *ok* (`e3_swap_recess_drive_repeat.py`). *Confirmed*. Starting state: `mk_nested.py`; the window was placed from the Library in the window. | **A swap replaces what the item gives and keeps what the person set**: class, type, mapped psets, symbol and detail-by-rule come from the new item; name, tag, placement, host link and a detail the person picked stay | furniture swaps (desk ↔ table), a fitting swapped for another make, a timber connector swapped for a steel one, any type change across classes | `write_record` replaces the template-given fields: it records which class and psets came from the template (as `Built_Parameters` already is). The swap re-runs `chosen` unless the copy's `ext.junction` was set by `set_hosted_detail`, refreshes `wall_host.symbol`, and re-places the cut (size and recess depth) in the same step. With no hosted role on the new item, the cut is mended and the link goes | M | no |
| I4 | `ui/tree_rows.rs:205` (Junctions › By detail / Problems), the junction row label | **The Problems list does not scale.** In the load model, 75 copies lost their host. *Problems* shows 75 identical rows, *Hosted opening  lost: r…* (`i02-problems-view-75-lost.png`). No copy or host name is given, the reason is cut short in a wide dock, and nothing groups them. *By detail* shows 300 identical *Hosted opening* rows, the 75 to fix unmarked among them (`i01-junctions-by-detail-300-identical-rows.png`). Sheet sets and schedules come next and will point people here. *Confirmed* (window). Starting state: `scripts/e7_load.py` (20 walls × 15 socket boxes, 10 beams × 20 fittings, a 40-copy Repeat; 5 walls deleted). | **A problem row names its element and the failed term**, and problems group by cause | lost cap plates, `copy_gone` purlins, near misses after a spacing change, stale hand values (*edit_needs_review*) | row label: the joining or hosted element's name, then its host or main. Subtitle: the junction's `words`. *Problems* groups by criterion (*host deleted · 75*) with Select all and Isolate on the group | S | no |
| I5 | `live/junction.rs:1150-1165` (`lost` with `{criterion: role}` when a binding does not resolve); junction rows bound to a Repeat copy (cause *suspected*: no dependency on the source's profile sketch) | **An applied junction that stops fitting says *lost: role*, not the failing term.** A lap detail asks for the drawn face *Lap face*, and the face is renamed in its sketch. The junction turns *lost · role*. The review for the same pair says *"the main is met on its Splice face; the detail needs Lap face"* (`scripts/e5c.py`). A joining member moved off the lap, or turned 30°, also reads *lost · role*. A shorter overlap that still touches reads *outside · overlap 1000 / min 1500*, which is right (`e5b.py`). **On a Repeat copy**, the same rename leaves the junction *ok* until something else moves. Then it turns *lost · role*, while the review lists it as *applied* with no words (`scripts/e5d.py`). *Confirmed* (scripts; no frame). | **An applied junction reports the same words as the review** (core `miss_words`) | every detail on every meeting kind: cap plates after a beam moves, cleats after a purlin slides, hosted fittings after a face change | when a binding no longer resolves, run the rule's terms against the members' current meeting and store `words`. Junctions bound to a copy depend on the Repeat source's recipe and its sketch | M | no |
| I6 | Repeat over a source that hosts (`live/repeat`, `formats/ifc/export.py` openings by host) | **What a Repeat of a hosting wall gives is undefined.** A wall with a hosted window, repeated twice: both copies show the hole (the cut is in the shared definition), with no window. The IFC writes 3 walls, 1 window and 1 opening, so the copies' holes are body geometry, with no opening element. Grouping wall and window first, then repeating the group, gives 3 walls and 3 windows. Still only 1 `IfcOpeningElement` and 1 `IfcRelFillsElement`: the copies' windows fill nothing (`scripts/e9_repeat_hosting_wall.py`, `e9b.py`). *Confirmed* (scripts). | **Cuts and fills per copy**: what is cut in the source is written per copy, as repeat-refs does for a junction along the Repeat (`along_this`) | wall panels with windows, precast slabs with sleeves, rafters with drilled cleats, any arrayed host | *Decision Q1*. The IFC part does not wait on it: each copy that carries the source's cut gets its own opening element, filled by that copy's fill when it has one | M | **yes** |
| I7 | `live/component.rs:1010-1018` `groups_of` (*Unknown placement*), `component_info` `:1189` (cause *suspected*: copies are not resolved as placements) | **A Repeat copy of a parametric component is not a component to the inspector.** `component_info` returns nothing for a copy, and setting a value on it fails with *Unknown placement*. In the window, clicking a copy selects the Repeat, and a double-click enters the window's own definition (*Editing Window 900 × 1200*), never the copy (`i11-repeat-of-window-selected.png`, `i12-double-click-copy-enters-definition.png`). The source's values drive every copy, including a Drive from… part (`e3_swap_recess_drive_repeat.py` F: all pass). *Confirmed*. Starting state: `scripts/mk_repcomp.py`. | **A copy says what it follows**, and a refusal says why | windows along a façade, chairs along a table, bolts in a pattern, posts along a fence | *Decision Q2*. Either way, the refusal names the Repeat (*"This copy follows its Repeat's source: edit the original"*), never *Unknown placement* | S | **yes** |
| I8 | `core/bim.py` `quantities_csv` (the name column) | **The schedule rows of component copies have no name**: a placed Window, Door or Socket box is `IfcWindow, '', 1, und`. Doors of different types can't be told apart, and a swapped door shows only its old class (I3). Schedules are the next roadmap item. *Confirmed* (`scripts/e10_schedules.py`). | **A schedule row carries the type** (`ifc.type`, registry name) | every component schedule: doors, windows, furniture, fixtures, fasteners | `quantities_csv` adds the type name (and the copy's name) from the registry | S | no |
| I9 | `docs/development.md` (Setup: `cargo build --release …` with no `PYO3_PYTHON`) | Following the setup links the app to the newest Homebrew Python (3.15 here), not the venv's (3.13). Booleans then fail at run time (*No module named 'manifold3d'*), and the first hosted window placed in the window was *rolled back*. `scripts/build_native.sh --with-launcher` sets `PYO3_PYTHON`. *Confirmed* (session log; rebuilt with `PYO3_PYTHON=.venv/bin/python`). | one build recipe | every contributor; CI already uses the script | the doc's Setup runs `VENV=.venv scripts/build_native.sh --with-launcher` | S | no |

Rows by size: S 5 (I1, I4, I7, I8, I9) · M 3 (I3, I5, I6) · L 1 (I2).
All nine are confirmed: I2, I3, I4, I7 and I9 in the window, the rest by
scripts. Two causes are suspected (I5 for copies, I7).

## Owner decisions

| Q | Question | Notes |
|---|---|---|
| Q1 | A Repeat's source has a component hosted in it, or cuts made for one. What should each copy get from that: the same cut with no fill, the cut and a copy of the hosted component, or nothing? Today the copies get the cut and no fill, silently. (I6) | Repeating a group that holds both is a person's way to get both today. It works for geometry once I2 lets the grouped wall host. |
| Q2 | A copy made by a Repeat of a parametric component: may it take its own values (*This copy*, *Custom*) like a free copy, or does it always follow the source's? (I7) | Per-copy values would break the shared definition the Repeat instances. Either answer needs a clear word in the inspector. |

## Looked at and fine

- **Hand position on a Repeat copy, with a purlin anchored to that copy**
  (driven edits × repeat refs). The purlin follows the hand move, stays on
  the hand-placed copy through a spacing change, and comes back to the
  station on *Follow source*. Undo to empty and redo, save and reopen are
  clean (`scripts/e2_driven_with_hosted.py` C).
- **Hand outline on a slab whose walls host a door** (driven edits ×
  hosting). The door follows its moved wall, and the slab keeps its hand
  outline, then follows on *Follow source*. Deleting the door's wall leaves
  the door in place, its junction *lost · host*, and that survives a
  reopen. Undo to empty and redo are clean. Save, open, save is
  byte-identical. The IFC has IfcDoor, IfcDoorType, the opening, fills and
  voids (`e2` D).
- **Drive from… inside a Repeat.** W on the source re-lengths the driven
  rail in every copy. A spacing change, undo and redo, save and reopen are
  clean (`e3` F).
- **Recess** (hosting-2): the depth and the detail survive undo and redo,
  save and reopen; the IFC says `.RECESS.`. Only the element is missing
  (I1).
- **Drawn face label in a lap on a Repeat copy** (drawn faces × junction
  faces × repeat refs): the rule matches on the label. Moving the copy off
  the lap is reported (as *lost · role*, I5). The label survives save and
  reopen, and save, open, save is byte-identical (`e5_drawn_lap_repeat.py`).
- **Grouping a wall with its hosted window after placing it**: moving the
  group or the wall keeps the window linked and its opening. Only a hand
  move of the window inside the group fails (I2).
- **Load** (`scripts/e7_load.py`; 822 rows, 500 junctions, 1032
  placements):

  | Action | Time |
  |---|---|
  | placing 300 socket boxes | 14 ms each |
  | moving one wall with 15 openings | 33 ms |
  | moving all 20 walls (300 openings re-cut) | 614 ms |
  | moving the 10 beams (200 fittings) | 4 ms |
  | Repeat count 40 → 60 | 9 ms |
  | deleting 5 walls (75 hosts lost) | 3 ms |
  | save (331 KB) | 107 ms |
  | open | 78 ms |
  | IFC export | 167 ms |

  I did not check, in that run, that the 200 fittings moved with their
  beams (the small cases do). The 614 ms is the only edit worth a look.
- **Lived-in file.** A model saved by `49c2b0790` opens on this main with
  all 37 rows *ok*. It holds a ring of walls, a slab and a strip footing
  along them, a legacy `library_host: "wall"` window with the bundled
  Window opening, two cap plates with bolts and welds, and a Repeat. Bolt
  and plate schedules match the old ones; the IFC has the window, its
  fill, 4 assemblies, the slab and the footing. Moving the window's wall
  works, and save, open, save is byte-identical (`scripts/gen_old.py`,
  `scripts/open_new.py`).
- **Regressions across the merges**: none found beyond I1. I1 came with
  hosting as a role (components-2, then any host in hosting-2), and no
  test asserts that the hosted element itself reaches the IFC.

Frames: `frames-council-interplay/i01…i12` (2x; not committed).
