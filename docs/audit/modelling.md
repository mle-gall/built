# Generality audit: modelling

Area: the Sweep tool with its presets and modes (Column, the chip), Live
cut, Repeat and Move copy, the Wall, Slab and Footing presets and what they
track, member roles and assembly role rules, junction detection, meetings
and criteria with the Junction tool, the Sketch workspace drawing modes,
and the garage beats (docs/beats/garage/). Audited on origin/main
`9a25cf020` (2026-11-29).

The test for each row: is it a special case of a missing general concept
(docs/general-base.md: features are reusable primitives, trades are
presets)? Each row names the concept, at least two other trades or uses
that need it, and the smallest general change. Rows are ordered by impact.

Sizes: S under a day, M one to two days, L more. *Decision* rows stop at
the question; nothing is built for them.

## Findings

| # | Where | What it special-cases | Concept | Who else needs it | Proposed change | Size | Decision |
|---|---|---|---|---|---|---|---|
| M1 | `live/along.rs` `is_wall`, `live/junction/walls.rs` `apply_ends`, `live/junction/hosting.rs`, `live/roles.rs` `rule_in`, `tools/sweep.rs` (chip name, attachment, `wall_junctions`), `live/mod.rs` `Edit::Create` default class | **A wall is "a sweep whose profile key is `basic/wall`"** in eight places. A wall drawn with any other section (a Rectangular section, a drawn cavity or retaining wall profile, a pack's wall type) classed IfcWall gets no runs, no slab ring, no footing run, no corner junctions, no hosted doors, and takes a member role (Column/Beam). The meeting index alone already reads the record class (`meetings.rs` `WALL_CLASSES ∥ basic/wall`) | **Element kind from the record class**, the profile being only its section | retaining walls and parapets (drawn sections), timber stud partitions, curtain walls, fence panels, a precast wall type from a pack | one predicate `live::walls::is_wall(t, row)`: a linear sweep whose preset record or placement record class is IfcWall/IfcWallStandardCase/IfcCurtainWall, or (older files) whose profile is `basic/wall`; used by every site above. The Sweep tool asks the armed preset's class, not the profile key | M | no |
| M2 | `live/along.rs` (`walls_of`, `wall_run`, `room_at`), `tools/sweep.rs` `along`, chip "along N walls" | **Runs are runs of walls only.** A ring of beams round a bay, a line of joists, a row of purlins, a run of timber plates is never a run, so nothing can be placed along or over them | **A run of members of one kind** (same class as the one under the pointer): walls, beams, joists, purlins | edge trims and ring beams along beams, a sole plate along studs, a gutter along eaves beams, flashing along a run of rafters | `along` reads the members of the hovered member's class (walls stay walls), the chip says the class's plural ("walls", "beams", "members") | M | no |
| M3 | `addons/steel-connections-en` Chequer plate; beat 5 (`type 2600;5190` from a measured corner) | **A deck is drawn as a free rectangle measured by hand.** Nothing relates the plate to the beams it lies on: move a beam and the deck stays | **An extrusion over members**: its outline is the plan footprint of the members it lies on (their hull), at their top, kept live like a slab in its walls | floorboards or OSB over joists, roof sheeting over purlins, grating between beams, a composite slab on steel beams, a roof slab on top of a ring of walls, ceiling boards under joists | a fourth face for `along`: `"over"` (hull of the members' footprints at their highest top). Sweep with an extrusion preset: Shift-click adds members, a click on the last places the plate over all of them; a ring of members still offers inner/outer/centre with Tab, and now *over* too | L | no |
| M4 | `tools/copy_history.rs` `MoveCopies::repeat_source` | **A Repeat needs exactly one group as its source.** A Move copy of several members, or members plus loose lines, falls back to baked copies, so beat 4 groups the truss with ⌘G first. general-base.md §5.4 says "the selection is the source" | **The selection is the source**: several objects or loose geometry are wrapped in one source group in the same step | a stud with its noggins, a purlin with its cleats, a window with its lintel, a bay of rafters and their ties | when the array value arrives and the copy's source is not one group, wrap the selection in a new group (Make Group) and repeat that, in one History step | M | no |
| M5 | `start_view.rs` `STEEL_PRESETS`, `start_host.rs` (`live_seed_presets`), Sweep › L "Draw as Column" | **Upright placement exists only as a Column preset the Steel template seeds.** In a Blank model (the garage) there is no upright mode; beat 5 stands its columns up with ↑ and a typed length. The preset also re-states the class the role rule already gives a vertical member | **Upright: a Sweep placement mode** for any profile and any preset (`direction: "vertical"` stays a preset value) | timber posts, piles (downwards), hangers and drop rods, stair stringer posts, fence posts, pipe risers | Sweep › L lists *Upright* (and *Two points* to leave it) whatever is armed; the chip says "upright"; the template stops seeding a Column preset (models that have one keep it working) | M | no |
| M6 | `live/along.rs` `under_slabs` | **A strip footing reads the walls but not the slab it goes under.** The slab is not an input: a slab made thicker or moved leaves the footing in the slab until a wall changes | **What an element stands on is a reference** (a support), so its edits re-evaluate the element | pads under columns on a slab, a sole plate on a slab, a wall's base on a slab, a kerb on a deck | `along.apply` records the extrusions found under the run as `along.under` references; the row depends on their stock | S | no |
| M7 | `tools/sweep.rs` `preset()`, `chip()` | **The chip invents a preset name**: no preset armed reads "Member · I section"; profile keys give "Wall" and "Timber member" in app code | **The chip names a preset only when one is armed**; otherwise the profile is its own name (as a type already is: "HEA 200 · centre · 0°") | every profile placed without a preset: drawn sections, Library profiles, the parametric families | no preset: the profile's name alone ("I section · centre · 0°"); the two trade words go | S | no |
| M8 | `tools/cut.rs` (Resume after D, hover after D) | **Drawing a section (D) swaps the armed cut preset for an unnamed "Opening"**, whatever was armed (a notch, a penetration with clearance) | **The armed preset keeps; D only changes its cutter kind** | timber notches and housings drawn by hand, a cope drawn on a steel end, a service penetration's own shape | set `cutter_kind: section` on the armed preset; fall back to the bundled Opening only when nothing is armed | S | no |
| M9 | `live/meetings/classify.rs` (post bearing) | **The carried member's contact face is "flange_outer" only for the family named `i`**; a channel, a tee or an angle carried on a post reads "top" | **The face role from the section** (it has flanges) | channels as trimmers on posts, tees on columns, a timber I-joist on a post | `face = if the outline has a flange { flange_outer } else { top }` | S | no |
| M10 | `live/meetings.rs` cover criterion, beat 5 (`5190` typed from flange to flange) | **A beam drawn centre to centre between two columns ends over the column centre**; the Cap plate's cover criterion (70 mm past the meeting) makes it a near miss, and the tool says "draw it on". The beat draws to the far column's outer flange by hand | **A detail may set the end of the member it seats** (extend to the support's far face), or a near miss carries a fix on the model as well as Widen | timber beams on posts drawn on the grid, purlins on rafters drawn to rafter centre lines, joists on a wall plate | *Decision Q1* | M | **yes** |
| M11 | beat 4 (`type joist` for a king post and rafters), `addons/timber-joints` Timber joist (`locks.class: fixed`, IfcBeam JOIST) | **A truss is swept with a use-named preset that fixes its class**: the king post and both rafters file as joists. Roles from direction cannot apply because the preset fixes the class | **Role from direction for a timber section** (a preset with its own `values.roles`: Post, Joist, Rafter), and a Truss assembly rule like Stair (chord, rafter, post) | timber trusses and steel lattice girders, portal frames, stud walls (stud, plate, nogging), ladders | *Decision Q2* (pack content: for the library lane) | S–M | **yes** |
| M12 | beat 3 (`click` under each of four walls) | the footing goes along the whole ring on the first click; the next three clicks are refused ("already along these walls") and only make the beat look like one footing per wall | none (beat clean-up) | — | one click | S | no |
| M13 | beat 4 (`key delete` after Sweep › Enter) | since fix/presets-1129 Sweep › Enter consumes the loose lines; the Delete step is left from before | none (beat clean-up) | — | drop the step once the take shows nothing else selected | S | no |
| M14 | beat 1 (`click` Blank) | Enter on the Start page opens the highlighted row, which on a lived-in profile is the newest recent | **Enter = the highlighted row** is consistent with every list; the click is what a person does | — | no change in this lane (Start page). *Decision Q3* records the question | S | **yes** |
| M15 | `tools/sweep.rs` `along` refusal "already along these walls" | the refusal names walls for any run | follows M2 | — | the class plural | S | no |

### Looked at and kept

- **Slab, Raft, Pad and Strip footing** are data on one generator (`depth`,
  `edge`, `shift`, `fit`, `along`): general already. The Sweep tool reads
  the armed preset's fields, never its name.
- **Roles and assembly rules** are data (`structure.roles`,
  `structure.assemblies`, a preset's `values.roles`); Stair is a built-in
  rule, not code per stair.
- **Junction rules** match by class, profile family, type ticks and
  ranges; no detail is keyed on its name. The cover criterion is a general
  rule term.
- **Sketch workspace** modes (`use: profile | section`) are the two uses of
  one 2D shape: the Library lane owns the kind and tab question.
- **Live cut** anchors, operations and end fittings are general; only M8
  special-cases.
- **Move copy and Repeat** rules (count, divide, spacing, fit) are general;
  only M4 limits the source.

## Owner decisions

| Q | Question | Recommendation |
|---|---|---|
| Q1 | A beam drawn centre to centre over a column top (on the grid, as people draw): should a seating detail (Cap plate) lengthen it to the column's far face as part of the detail (a fitting on the joining member it seats), or should the near miss offer "Extend the beam 95 mm" as a one-click fix beside Widen? | **A near-miss fix on the model**: the detail stays a detail and the member's length stays the user's, but the fix is one click (and the review's Apply all can apply it). |
| Q2 | Timber presets named by use fix their class (Timber joist is IfcBeam JOIST), so a truss swept with it files its posts and rafters as joists. Add a **Timber member** preset (C24 45 × 145, role from direction: Post · Joist · Rafter) to the timber pack and a built-in **Truss** assembly rule (chord, rafter, post; tag Truss, IfcElementAssembly TRUSS) like Stair? | **Yes to both**; the beat then sweeps "Timber member" and its frames read Post and Rafter. |
| Q3 | The Start page highlights the newest recent on a lived-in profile, so Enter opens it. Keep Enter = the highlighted row, or always highlight Blank (templates) so Enter makes a new model? | **Keep**; the beat clicks Blank as a person does. |

## For the library lane

- **L1. Profiles and Sections** (owner question): the Sketch workspace's
  `use: profile | section` is the only difference; Sweep and Cut both take a
  2D shape. One kind (this lane only reads it).
- **L2. Timber member preset** (Q2): pack content in `addons/timber-joints`.
- **L3. Default class by profile key**: `live/mod.rs` `Edit::Create` gives
  IfcWall for `basic/wall` and IfcBeam for everything else before the
  preset or role decides. M1 keeps the wall default and replaces the beam
  default by the role rule's class; the library lane owns the record
  defaults' wording.
- **L4. Chequer plate**: `addons/steel-connections-en` keeps it; with M3 it
  is placed over beams. Its `object_type` is the only "deck" word; nothing in
  code names it.

## Overlaps with refactor/audit-library

Listed after the rebase (see the report at the end of the lane).
