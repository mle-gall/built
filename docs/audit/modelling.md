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
| M9 | `live/meetings/classify.rs` (`face`, post bearing) | **The carried member's contact face is "flange_outer" only for the family named `i`**; a channel, a tee or an angle carried on a post reads "top" | **The face role from the section** (it has flanges) | channels as trimmers on posts, tees on columns, a timber I-joist on a post | families publish their face names (`flange_outer`, `web` for I and channel, `top` for a tee's flange), read by the classifier instead of `family == "i"`; the junction frames (`junction.rs` `facing`) read the same table. Not a one-line change: a channel's faces move every rule that matched them as `top`/`side` | M | no (not built: see Status) |
| M10 | `live/meetings.rs` cover criterion, beat 5 (`5190` typed from flange to flange) | **A beam drawn centre to centre between two columns ends over the column centre**; the Cap plate's cover criterion (70 mm past the meeting) makes it a near miss, and the tool says "draw it on". The beat draws to the far column's outer flange by hand | **A detail may set the end of the member it seats** (extend to the support's far face), or a near miss carries a fix on the model as well as Widen | timber beams on posts drawn on the grid, purlins on rafters drawn to rafter centre lines, joists on a wall plate | *Decision Q1* | M | **yes** |
| M11 | beat 4 (`type joist` for a king post and rafters), `addons/timber-joints` Timber joist (`locks.class: fixed`, IfcBeam JOIST) | **A truss is swept with a use-named preset that fixes its class**: the king post and both rafters file as joists. Roles from direction cannot apply because the preset fixes the class | **Role from direction for a timber section** (a preset with its own `values.roles`: Post, Joist, Rafter), and a Truss assembly rule like Stair (chord, rafter, post) | timber trusses and steel lattice girders, portal frames, stud walls (stud, plate, nogging), ladders | *Decision Q2* (pack content: for the library lane) | S–M | **yes** |
| M12 | beat 3 (`click` under each of four walls) | the footing goes along the whole ring on the first click; the next three clicks are refused ("already along these walls") and only make the beat look like one footing per wall | none (beat clean-up) | — | one click | S | no |
| M13 | beat 4 (`key delete` after Sweep › Enter) | since fix/presets-1129 Sweep › Enter consumes the loose lines; the Delete step is left from before | none (beat clean-up) | — | drop the step once the take shows nothing else selected | S | no |
| M14 | beat 1 (`click` Blank) | Enter on the Start page opens the highlighted row, which on a lived-in profile is the newest recent | **Enter = the highlighted row** is consistent with every list; the click is what a person does | — | no change in this lane (Start page). *Decision Q3* records the question | S | **yes** |
| M15 | `tools/sweep.rs` `along` refusal "already along these walls" | the refusal names walls for any run | follows M2 | — | the class plural | S | no |
| M16 | `live/reference.rs`, `live/junction.rs` (found while replaying beat 5 after M4) | **References do not resolve into the copies of a Repeat whose source is a group.** Once beat 5's column pair is a Repeat (M4), a beam whose end is anchored to a copied column turns `ref_lost`, and the four Cap plates on copied columns size from nothing (`invalid_profile`, "4 to fix"). Junctions along a Repeat work today only when the source is the member itself | **A reference to "copy k of Repeat R"**: an anchor or a junction role binds to a station of the Repeat and the member inside it, resolved per copy | purlins anchored to a repeated rafter, hangers on a repeated joist, a deck over a repeated bay, cleats on repeated portal frames | `Reference::Element` gains the station (`repeat`, `k`) and the resolver walks into the copy's definition; junction roles keep that path, the meeting index already lists the copies | L | no (not built in this lane: L) |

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

## Status after the fix phase

| # | Status | Where | Tests |
|---|---|---|---|
| M1 | done | `live/kind.rs` (new), `along.rs`, `junction/walls.rs`, `junction/hosting.rs`, `roles.rs` `rule_in`, `meetings.rs`, `tools/sweep.rs` `walls()` | `tests/test_audit_modelling.py` (walls on a Rectangular section classed IfcWall make a ring, a slab and a footing, take no role; a reclassed wall is a beam run), `kind.rs` unit test |
| M2 | done | `along.rs` `run_kind`, `members_of`, `wall_run` (kind and noun), chip words | `test_a_ring_of_beams_is_a_run_with_faces_over_it` |
| M3 | done | `along.rs` `over`, `hull`, `over_members`, `apply` (face `over`); `tools/sweep.rs` `over_run`, Shift-click, Tab's fourth face; `record_queries.rs` `sweep_over`; `live_over_members` | `test_a_plate_over_two_beams_covers_their_footprints_at_their_top_and_follows_them`, `along.rs` hull test; frames `frames-audit/handson/h5…h8` |
| M4 | done | `copy_history.rs` `wrap_source`, `move_gesture.rs`, `doc/history.rs` `fold_last` | `test_a_move_copy_of_several_objects_and_loose_lines_becomes_one_repeat_in_one_step`; beat 4 without ⌘G |
| M5 | done | `tools/sweep.rs` `set("upright")`, chip "upright", `chrome_actions.rs` `upright_row` (both pickers), `start_view.rs` (no seeded Column), `status_hints.rs` | `upright_is_a_mode_of_any_profile_and_preset_without_a_column_preset`, `test_the_steel_template_seeds_no_column…`, older models' Column kept (`test_presets_1129.py`); frames `h3-list`, `h4-upright` |
| M6 | done | `sweep.rs` `Along.under`, `along.rs` `under_slabs`, `apply` | `test_a_strip_footing_under_a_slab_follows_the_slab_in_the_same_step` |
| M7 | done | `tools/sweep.rs` `preset()`, `title()`, `chip()`, spec `preset` null without one | `with_no_preset_the_chip_names_the_profile_only`; frame `h1-chip-no-preset` |
| M8 | done | `tools/cut.rs` `section_drawn` | `a_section_drawn_with_d_keeps_the_armed_preset` |
| M9 | not built | — | a family face table is M, and it changes which existing rules match channels; left for a junction lane |
| M10, M11, M14 | decision | — | Q1, Q2, Q3 |
| M12, M13, M15 | done | beats 3 and 4; refusal by noun | the take |
| M16 | found, not built | — | beat 5 shows it (below) |

**The garage take after the fixes** (`frames-audit/take3/`): beat 3 makes
one footing under the ring with one click; beat 4 sweeps the truss and
arrays its four members into one live Repeat (`/12`, then `600`) with no ⌘G;
beat 5 stands the columns up, and its `2x` on the column pair now makes a
Repeat of the pair (M4), so Zoom Selection takes one Shift-click. The Cap
plate review lists all five other meetings, but after Apply the four on
copied columns are "to fix" and the second beam is `ref_lost` (M16), so
the deck goes over the first beam only. The beat keeps the person's steps
(no workaround): it shows the gap until references reach into Repeat
copies. With healthy beams the deck covers both
(`frames-audit/handson/h6-over-two.png`, `h8-deck-side.png`).

## Owner decisions

| Q | Question | Recommendation |
|---|---|---|
| Q1 | A beam drawn centre to centre over a column top (on the grid, as people draw): should a seating detail (Cap plate) lengthen it to the column's far face as part of the detail (a fitting on the joining member it seats), or should the near miss offer "Extend the beam 95 mm" as a one-click fix beside Widen? | **A near-miss fix on the model**: the detail stays a detail and the member's length stays the user's, but the fix is one click (and the review's Apply all can apply it). |
| Q2 | Timber presets named by use fix their class (Timber joist is IfcBeam JOIST), so a truss swept with it files its posts and rafters as joists. Add a **Timber member** preset (C24 45 × 145, role from direction: Post · Joist · Rafter) to the timber pack and a built-in **Truss** assembly rule (chord, rafter, post; tag Truss, IfcElementAssembly TRUSS) like Stair? | **Yes to both**; the beat then sweeps "Timber member" and its frames read Post and Rafter. |
| Q3 | The Start page highlights the newest recent on a lived-in profile, so Enter opens it. Keep Enter = the highlighted row, or always highlight Blank (templates) so Enter makes a new model? | **Keep**; the beat clicks Blank as a person does. |
| Q4 | Arraying several objects now makes one Repeat of a new group holding them (M4, as general-base.md §5.4 says). Until references reach into Repeat copies (M16), anchors and junctions on the copies fail, which beat 5 shows. Keep M4 and build M16 next, or array several objects as one Repeat per object (each a member source, which junctions along a Repeat already handle, but a later count edit changes one of them)? | **Keep M4, build M16**: one Repeat for what was copied together is what the person did; per-object Repeats drift apart on the first edit. |

## For the library lane

- **L1. Profiles and Sections** (owner question): the Sketch workspace's
  `use: profile | section` is the only difference; Sweep and Cut both take a
  2D shape. One kind (this lane only reads it). Done by the library lane.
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

Rebased on origin/main `435a877af` (refactor/audit-library merged). Its
"For the modelling lane" list against this lane:

| Library lane | Here | Status |
|---|---|---|
| M2 walls by `basic/wall` | M1 | done |
| M5 Column preset | M5 | done |
| M6 chip nouns | M7 | done |
| M7 Chequer plate deck | M3 | done (plate over members) |
| M8 "Pick the cutting section" | — | done ("Pick the cutting profile") |
| M1 Cut takes no Library profile | — | left: Cut › L listing Library profiles is a picker change (M) |
| M3 hosted fallback uid | — | left (S): first hosted detail whose rule takes the fill's class |
| M4 Cut shortcut uids | — | left (S): presets carry `values.key`; touches the starter pack's rows |

**L10 (timber and duct series as type tables), the matching check.** Every
timber and MEP detail rule matches by profile `family` only (`rectangle`;
`rhs`, `chs`) with no ticked types and no `library` prefix (only the AISC
rules use `library: "aisc/w"`). `meetings.rs` `role_misses` checks ticked
types only when a rule ticks some, and size ranges against the member's
outline dimensions otherwise, so a member placed as a type of a converted
series fits the same rules as long as the series keeps its family
(`rectangle` for timber, `rhs`/`chs` for ducts and pipes, as the rows carry
today). The type id becoming the member's profile key changes nothing for
these rules. Safe to convert; beat 4 then reads "Timber joist · 45 × 145"
on the chip.

**L13 (role-fixing presets), owner decision 2026-11-30: done.** Steel
column, Steel rafter, Steel member (EN), Wide flange beam (AISC), Timber
joist and Timber stud keep their profile and material; their class and
predefined type are defaults the role rule replaces (no class lock, no
object type, no node; rev bumped, rehashed). `roles.rs` `rule_in` ignores a
class lock (a lock still keeps a class outside the rule, such as a plate
or a railing, and `Edit::Create` files only those by class). Opening a file
saved with a fixing preset keeps each member's class as its manual role and
unlocks the model's copy (`roles.rs` `migrate`), so the next open finds
nothing to migrate. Detail rules already match on class (`role_misses`:
class, profile, types, size, face, end), which the role gives; none names
a preset. Tests: `test_a_preset_never_fixes_a_role…`,
`test_an_older_file_keeps_what_its_fixed_class_preset_gave_as_a_manual_role`;
`test_live_presets.py` takes Handrail as its fixed-field example. The take
plays (`frames-audit/take4/`): beat 4's truss sweeps with Timber joist and
its members take their roles from the default rule's direction bands
(vertical Column, level Beam, sloped Brace; not inspected member by member
in the frames), so they are no longer filed under a Joists node in a
Blank model (Q2's Timber member preset and Truss rule would name them).

**L17, owner decision: done.** The Repeat inspector's button reads *Edit
the original* (translated); linked files keep *Edit source*.

No file conflicts besides docs/general-base.md (both lanes appended a
section; both kept). The library lane's Profiles/Sections merge leaves the
Sketch workspace's `use` a property, which this lane only reads.
