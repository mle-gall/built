# Documentation: sheet sets, view templates, schedules and DWG (P6)

Technical design, branch `design/documentation`, on `origin/main` 0c09943b7.
Inputs: `built-publish/ux-p6/` (research, concept board, option A boards)
and the owner's decisions of 2026-12-04 (`decisions.md`). This is design
only: no product code changes. §5.3 records the one spike.

**Binding decisions.** P1 option A (in place), plus C's overview of all
sheets later. P2 views redraw by themselves in the background, and an
issued sheet waits for a new revision. P3 Schedules and Set recipes are two
new Library kinds. P4 revisions are P01, P02… per sheet, never renumbered
after an issue. P5 the DWG writer is LibreDWG. P6 door swing and window
sash leave app code for an openings add-on, and plan symbols replace the 3D
leaf in plans by default. P7 schedule cells can edit the model.

**Principles kept.** One concept is one Library kind, and trade content
lives only in `addons/`. Nothing hand-made is ever removed by a rerun. A
status is derived from facts, never stored. Status shows on the paper as
chrome, never as ink. The format is unreleased: no compatibility with
older builds, but every file from today's main opens (§1.7).

**Today (main 0c09943b7).**
- A frame shows a saved scene (`view_key = "scene:<name>"`,
  `sheet_frames/mod.rs` `frame_scene`); view templates only apply once to
  the front viewport (`library_host/views.rs` `apply_view`).
- Frames draw on the main thread, one per UI frame (`workspace.rs`
  `before_frame`). The HLR kernel drops the GIL (`model/hlr_api`
  `hlr_drawing`); input collection (`sheets/geometry.rs`
  `sheet_frame_geometry`) holds it. The page cache is keyed by frame
  fields, so **orthographic vector frames never redraw on a model change**
  (only *Update view*), and export re-runs HLR for every frame.
- Placed schedules are static text, 21 rows a sheet (`deliveries_host.rs`
  `place_schedule`). The sheet DXF (`sheets/dxf.rs`) is R12 LINE, SOLID,
  TEXT. DWG is import only.
- The opening symbol (`hosted_openings.rs` `symbol`) is a free string drawn
  only as a 3D viewport overlay; it never reaches plans or sheets.
- Storeys are registry entries (`core/bim_registry.py`) plus the record
  field `storey`; façades are not objects; section planes carry a tag.
- Packs carry preset rows only (`live/pack.rs`). Problems are derived from
  live rows (headings in `built_types/src/problems.rs`); there is no
  report API.

---

## 1. Data model

### 1.1 Sheet (`Composicion`, widened)

The sheet records stay in the document arena (`sheets/composition/
schema.json`, read by `sheets/model.rs`). **New fields** on `Composicion`:

| Field | Type | Meaning |
|---|---|---|
| `number` | str | `A-101`. Unique in the model (a duplicate is a Problem, never renamed). Today's `name` becomes the **title**; `name` keeps its key in the arena so every reader keeps working, and the UI says *Title*. |
| `set` | str | Key of a sheet set (§1.3), or `""` for *Not in a set*. |
| `made_by` | `{rule, object}` or null | The recipe rule key and the model object key (storey, façade, plane, schedule) that made it. Null for a hand sheet. |
| `revisions` | list of `{rev, issue, date, purpose, drawn}` | P01, P02… for this sheet. `issue` is an issue key (§1.4). `drawn` is the sheet's content stamp at issue (§3.4). Append-only once issued. |

A new item list **`schedules`** holds `TablaItem` records (a placed
schedule, §4.4), and `ItemKind::Schedule` joins `ItemKind::LISTS` in
`sheets/model.rs`. The title block (`Cajetin`) gains no fields: its
`campos` rows may name **record fields** with `{sheet.number}`,
`{sheet.title}`, `{sheet.rev}`, `{sheet.rev_date}`, `{set.name}`,
`{set.count}`, `{project.*}`, filled by `sheets/composition/fields.rs`.
`lamina` stays as the literal fallback and is migrated into `number`.

### 1.2 View frame (`MarcoVista`, widened)

| Field | Meaning |
|---|---|
| `template` | Key of the view template it follows (§1.5), or `""`. |
| `hand` | Map `field → value` of values changed on this view. The inspector shows them with *Follow* (as T3 for Repeat copies). Every template-driven field reads `hand[f]` if present, else the template, else the frame's own field. |
| `target` | `{kind, key}`: the storey, façade, section plane or schedule the view shows. A rule fills it; a hand view may set it. A frame with a `target` and a `template` builds its camera and cut from them; a frame without one keeps today's `view_key` (a saved scene), so hand frames are unchanged. |
| `drawn` | `{scope_seq, template_rev, key}`: the inputs the cached drawing was made from (§3.1). |
| `annotations` | Already a flag; hand annotation items gain `anchor` (§1.6). |

The frame's existing fields (`scale_n`, `style`, pens, `cut_fill`,
`hidden_lines`, `profiles`, camera) become the *resolved* values: written
by the redraw from template + hand, so every reader that exists today
(PDF, SVG, DXF, native page) keeps reading the frame.

*Built in S2* (`sheets/template.rs`). The frame gains `template` (the
model's template id), `template_rev`, `hand` and `target`; `drawn` stays
R1's frame key. The resolved values are written by the step that changes
them (follow, a hand value, a template edit), not by the redraw: R1's
frame signature holds `template`, `template_rev`, `hand` and `target`, so
exactly the frames a step restates redraw. The camera and cut are not
stored: `sheet_frames.saved_view` gives a following frame a saved view of
its own (`frame_template_view`: its target's camera, the template's hidden
tags, folders and style, the cut), built again when its inputs change, so
a moved plane or a grown model moves the view. A target that is gone (a
deleted plane, a renamed storey key) leaves the frame on its own view; a
template the model no longer keeps does too, and the inspector says
*Not in this model*. Following a template of another destination keeps a
copy in the model in the same step.

### 1.3 Set recipe (new Library kind `recipes`)

```jsonc
{"format": "built.set_recipe", "v": 1, "name": "Permit set",
 "paper": "A3", "landscape": true, "title_block": "<title_blocks item id>",
 "revision_scheme": {"prefix": "P", "digits": 2, "start": 1},
 "rules": [
   {"key": "plans", "name": "Plans", "enabled": true, "for_each": {"kind": "storey"},
    "template": "<scenes item id>", "number": "A-1{nn}", "title": "{storey} plan",
    "per_sheet": 1, "order": "elevation"},
   {"key": "elev", "name": "Elevations", "for_each": {"kind": "facade"}, "per_sheet": 2, …},
   {"key": "sect", "name": "Sections", "for_each": {"kind": "plane", "tag": "<tag key>"}, …},
   {"key": "sched", "name": "Schedules", "for_each": {"kind": "schedule", "items": ["<schedules id>", …]},
    "per_sheet": "fill", "number": "A-6{nn}"}]}
```

In the model a **sheet set** is the recipe copied in, plus state:
`ext["built.sheet_sets"] = {key: {recipe, left_out: [{rule, object}], made: {…}}}`.
`left_out` records pages deleted by hand so a rerun does not bring them
back. *Save recipe to Library* writes the recipe part only.
`for_each` kinds are generic, resolved by `sheets/sets/targets.rs`:
`storey` (registry storeys by elevation; the plan's cut height is relative
to it), `facade` (the four sides of the model's bounding box, unless the
model has section planes marked `elevation: true`, a new flag on
`SectionPlane`), `plane` (section planes, filtered by tag key), `schedule`
(listed). No trade words.

*Built in S2:* `SectionPlane.elevation` (kept in the file only when set;
the section inspector's *Use as elevation* / *Use as section*, protocol
`edit_section_plane` field `elevation`, `place_section_plane`
`elevation`). An elevation plane replaces the box façade on the side its
normal faces (N, E, S or W by its larger horizontal component; a plane
steeper than 45° is no façade); a view of that façade looks from the plane
and is cut by it. The side keeps its key (`facade:S` stays the south
façade, now the plane's); a second plane on the same side is listed by its
uid. `sheet_view_targets(scene)` lists storeys (by
elevation; *Lowest level* when there are none), façades and section
planes with these keys; G1's `targets.rs` reads the same lists. Each target has a stable key (storey registry
key, `facade:N|E|S|W`, plane `uid`, schedule id), so `made_by` survives
renames.

*Built in G1* (`sheets/sets/{recipe,targets,generate,anchor}.rs`). The set
lives in `plugin_data["built.sheet_sets"][key] = {recipe, recipe_id, name,
left_out, made}` (`made`: every `[rule, object]` page the set has made, so a
page missing at the next run was deleted by hand and joins `left_out`). A
page's object is its first target's `kind:key` (`storey:L0`, `facade:N`,
`plane:<uid>`, `schedule:<id>`; a schedule's continuation pages
`schedule:<id>#2`…); `made_by` also keeps the `title` the rule gave it (a
hand title is never replaced) and its `views` (a view deleted by hand from
a generated page is not added back). Numbers come from the rule's pattern at
the page's place in its rule, the next free one when it is taken; a page
keeps its number on later runs. A rule naming no template (or one in no
Library) follows a plain one of its kind kept in the model as `set-plan`,
`set-elevation`, `set-section` (overall dimensions; openings on plans).
`per_sheet` is 1–12 views side by side above the title block, or `fill`
(schedules: K2's `sheet_schedule_parts`, continued on new sheets numbered
next). The recipe's `title_block` fields go onto each page's default title
block. Generate and Update are one step (`sheet_set_generate`,
`sheet_set_update`); an issued page is not touched and the answer lists it
as `waiting`. The plain recipe (`set_recipe_plain`: plans per storey,
façades two to a page, sections) is what Generate set… runs when no Library
holds a recipe. R1's plugin digest leaves `built.sheet_sets` and
`library.recipes` out, so a run redraws only the views it changes.

### 1.4 Issues (per model)

*Built in S1* (`sheets/issues.rs`). The issues live in the journalled root
table `scene.sheet_issues` (saved as `sheet_issues` in the scene payload),
so an issue and a revision start are History steps like any other:
`{"store": "file" | "folder", "issues": [{key, date, purpose, sheets:
[{sheet: <uid>, number, title, rev, file}]}]}`. **Issue P03…** (the sheet
inspector today, the Changes drawer in U2; protocol `sheet_issue`) creates
one entry, fills each included sheet's open revision or appends its next
one, and keeps two files per sheet: `issued/<issue>/<number> <rev>.pdf`,
the page as the export writer prints it (the record a compare reads), and
`…/<number> <rev>.frames`, the frozen frames (`set_sheet_issued`'s payload,
plain data and arrays, read back without running code). An issue is never
edited or renumbered; a mistaken issue is superseded by the next. Undo
takes the whole issue back.

**Where they are kept (owner Q5).** `store: "file"` (default) keeps them
inside the model archive; `"folder"` keeps them next to the model in
`<model name> issued/<issue>/`. The Sheets menu's *Keep issued drawings
next to the model* switches it (protocol `set_issued_store`); the files
move at the next save, and going back to the file removes only the folder
files the table names. A recovery autosave always embeds them. A folder
drawing that is missing at open shows as *Issued drawing missing*, and the
sheet shows its current drawing.

**Revisions.** A sheet's last revision is *open* while its `issue` is
empty and *issued* otherwise. An issued sheet is frozen: R1's
`set_sheet_issued` installs the kept frames in every window (the plan is
read from the model, `sheet_frozen_members`), so its paper never redraws
until *Start P03* (inspector, protocol `sheet_rev_start`) or the first hand
edit on it, which asks once (owner Q3: *Start P03 and change* / *Cancel*;
locks and guides never ask). Frozen vector frames are still drawn from the
current model into a separate slot, so *Changed since P02* is known without
touching the paper; *Show P02* in the inspector puts an issued revision back
on the paper of an open one (offline: from the kept frames).

### 1.5 View template (Library `scenes`, v2)

`built.view_template` v1 (`library_host/views.rs`: camera, style,
hidden_tags, hidden_folders, section) becomes v2 by adding:

| Field | Values |
|---|---|
| `kind` | `plan` \| `section` \| `elevation` \| `3d` |
| `scale` | `n` of 1:n |
| `cut` | plan: `{height, depth_below, depth_above}`; section: `{depth}` |
| `crop` | `{to: "target" \| "storey_outline" \| "none", margin}` |
| `dimensions` | list of rule keys: `grid`, `overall`, `openings`, `rooms` (generic, run over classes the rule names) |
| `tags` | list of `{classes or condition, field}`: which elements get a field tag and which field (copy name, type name, any parameter) |
| `room_labels`, `levels` | field patterns, or off |
| `plan_symbols` | `off` \| `coarse` \| `fine` |
| `pens` | the frame's pen, fill and hatch fields as today |

`rev` is bumped on every save; frames record `template_rev`. Applying
stays possible (v1 behaviour); *following* is the new link. A v1 item opens
as v2 with `kind` from its camera (perspective → `3d`, else `plan` if the
camera looks down, else `elevation`).

*Built in S2* (`sheets/template.rs`, `upgrade`). As built: `drawing`
(`vectorial` or a shaded style key: the frame's `style`), `pens` (any of
the frame's pen, fill and hatch fields; what it leaves out stays the
view's own), `plan_symbols` adds `by_scale` (the default), `cut.height`
(1.2 m by default; `depth_below`/`depth_above` are not read yet), `crop.to`
(`target`: the view is centred on its target; `none`) and `camera.pitch`
(a v1 item's kind when it has one; else a level cut means a plan, an
upright one a section). `dimensions`, `tags`, `room_labels` and `levels`
are kept for G1, which runs them. The fields a template drives are
`DRIVEN` (scale, drawing, perspective, plan symbols, pens) and the plan's
`cut_height`; a view may hold any of them by hand. The Library detail
pane shows a v2 item's kind, scale, cut, plan symbols and drawing; *Save
view as template* writes v2. A template edit (`view_template_edit`) is one
step: the model's copy (its `rev` up) and every following frame restated.
R1 drops plugin-data steps that change only the model's view templates
from its "unknown step" rule (a digest of the rest of the plugin data), so
a template edit redraws its views and no other.

### 1.6 Generated and hand items, re-anchoring

Every sheet item gains `gen`: `{rule, frame, source}` when a rerun made it
(a view frame, a rule's dimension, a field tag, a room label), absent when
the person made it. **A rerun replaces exactly the items whose `gen.frame`
is the frame being redrawn**, matched by `gen.source` (a stable key such as
`dim:overall:x`, `tag:<element pid>`) so an unchanged generated item keeps
its key and its hand-moved offset (`hand.offset`).

Hand annotations (dimension, label, callout, level) store `anchor`:
`{frame, element: <persistent id>, point: <persistent vertex/edge id or
local param>, world: [x,y,z]}` (persistent-ids). After a redraw each anchor
is resolved: element and point found → moved to the new projection
(*kept*); found with a changed position → *moved* (shown in Changes);
element or point gone → **lost**: the item stays where it was, gets a red
chrome mark, and is listed in Problems. Nothing is ever deleted by a rerun.

Lost annotations are a **derived Problems source**, like junction rows:
`sheets/status.rs::lost(model)` reads the anchors' last resolution from the
frame cache; the heading *Annotation point lost* joins
`built_types/src/problems.rs`, and `readiness.rs` counts them for the
Handover check *No lost annotation*.

*Built in G1* (`sheets/sets/anchor.rs`). The rules run are `overall` (the
view's width below it and height on its left, between its outermost model
points; a plan only within its storey's band), `openings` (each hosted copy
the view's cut crosses: its width, on the side away from the middle),
`rooms` (each `IfcSpace` the cut crosses: its two lengths) and tags
(`{classes, condition, field}`: K1's condition and field grammar, the text
pointing at the element's point nearest its middle); `grid` says the model
has none. Generated items are `CotaItem` and `EtiquetaItem` with `gen:
{rule, frame, source, sep | at}` (what the run wrote): a line or a text a
person moved since keeps its place. Their ends bind to model vertices as
the Dimension tool binds them (`anchor_uid`, `a_world`/`b_world`, holds), so
they follow the model between runs. The anchor is today's hold
(`annotation_anchor::Attachment`: occurrence path, element key, vertex
keys). A hand end is **lost** when its hold no longer resolves and no
vertex stands where it was (`lost_items`); it is derived each time, so an
undone erase finds it again, and a file keeps a lost hold as `{kind, path,
vertices: [], lost}` so it reopens lost. `status::lost` counts these with
the S1 ones (bound to a view no longer on the sheet); the paper shows a red
ring at each lost end (chrome); Problems (the Project panel's checks) and
the Handover check list them as *Annotation point lost* for a delivery
that prints sheets. *Moved* (in Changes) is U2's.

### 1.7 Derived status and migration

Status is a function, `sheets/status.rs::status(sheet) -> Status`:

| Status | Fact |
|---|---|
| (none) | every frame's `drawn` equals its current inputs and no schedule changed |
| *Out of date* | some frame or schedule has stale inputs and a redraw is queued or running |
| *Changed since Pnn* | the sheet's latest revision is issued, and its content stamp now differs from `revisions[-1].drawn` |
| *Left out* | a recipe rule would make this page and `left_out` names it (shown under the set, greyed) |
| *Hand* | no `made_by` (also after its rule is deleted) |
| *Lost n* | n hand annotations unresolved (§1.6) |

**Migration on open** (no format guard): sheets get `number` from
`cajetin.lamina` (or `S-{index}`), no `made_by`, no set; frames get no
template; `doc_model` writes the new defaults. Static schedule text placed
by today's `place_schedule` stays text (hand items). The `requires` list
gets no new entry because older builds are not supported.

### 1.8 Library kinds and add-on packs

`built_render/src/library_store.rs` `KINDS` gains `recipes` (*Set recipes*)
and `schedules` (*Schedules*), both `model_first: false`, with providers
`library_host/recipes.rs` and `library_host/schedules.rs` registered in
`library_host.rs` `PROVIDERS` and their *Use* actions in
`destinations.rs`. A model keeps its own copies under `library` entries,
as title blocks do.

**Packs carry items.** Today a pack holds preset rows only. Pack format 2
gains an optional `items: [{"kind", "file"}]` list beside `rows`, each
file `items/<kind>/<id>.json` holding a Library item (`schedules`,
`recipes`, `scenes`, `title_blocks`), hashed in `files` like a row.
`live/pack.rs` verifies and installs them into the chosen destination with
the rows, all or none. `scripts/build_addons.py` packs them. An item may
name rows of its own pack (a schedule's condition names a class, never a
pack), so the openings add-on can ship *Door schedule* and *Window
schedule*, and a steel pack a *Member list*.

---

## 2. Plan symbols as template parts

### 2.1 The part

A content kind in templates (docs/templates.md §1.2, `contents[]`), built
in slice P1 (`live/plan_symbols.rs`):

```jsonc
{"key": "plan", "name": "Plan symbol",
 "plan_symbol": {"detail": "fine",                  // coarse | fine
   "hides": ["leaf", "handle_*"],                   // part keys (or master child names) not drawn where this symbol draws
   "pen": "thin",                                   // style pen class: thin | medium | cut
   "items": [
     {"polyline": {"points": [["frame", 0], ["frame + leaf_t", 0], ["frame + leaf_t", "-(W - 2 * frame)"], ["frame", "-(W - 2 * frame)"]], "closed": true}},
     {"arc": {"center": ["frame", 0], "r": "W - 2 * frame", "from": -90, "to": 0}}],
   "mirror": [{"when": "hand == 'Right'", "x": "W / 2"},
              {"when": "swing == 'In'", "y": "depth / 2"}]}}
```

Coordinates are template-local (x along the face, y through it, as the
hosting frame in `hosted_openings.rs`), in the template's units (mm), each
a formula (`live/expr.rs`) over the template's parameters plus the extent
of its box parts (`x_min`, `x_max`, `y_min`, `y_max`, unless a parameter
has that key). Items are `line` (`from`, `to`), `arc` (`center`, `r`,
`from` and `to` in degrees from +x), `polyline` (`points`, `closed`) and
`fill` (a closed ring, drawn as its outline until a fill brush is wired),
each with an optional `when`, `pen` and `repeat` (`{count, step: [dx,
dy]}`, as a box part's). `mirror` reflects the whole symbol across `x = …`
or `y = …` for each entry whose condition holds (a door's hand, the side it
opens to). A template may hold one Coarse and one Fine part; a view asking
Fine falls back to Coarse, and Coarse falls back to the projection. Show
when applies as for any part. Drawing symbol parts with Line and Arc on the
plan plane in the editor is slice P2.

Rust: kinds are JSON keys tested in place. `plan_symbol` is never built as
geometry (`checked_parts` and `recipe_parts` skip it); `content_labels`
says *Plan symbol · 2D · Fine · n items*; `template.rs` `Compiled::new`
compiles its formulas and conditions, and `evaluate_at` checks it reads for
every type and Try case, naming the item ("Plan symbol item 2: radius −40
mm"); `template/session.rs` `part_field` writes `plan_symbol.*` paths, so
the editor's `=` fields reach it. `geometry_hash` ignores symbol parts, so
editing a symbol rebuilds no 3D definition. Each part's group records its
key (`ext["built.part"]`, set by `component.rs` `box_group` and the recipe
part builder); a master's children match by name.
`plan_symbols::evaluate` returns polylines in the copy's frame (arcs in 5°
steps); a plan computes them once per value set (template, type, values).

### 2.2 How a view draws them

A frame's detail is its `plan_symbols` field (`""` the view default,
`off`, `coarse`, `fine`; the frame inspector's *Plan symbols*). The default
is by scale (owner Q6, built in S2: `plan_symbol_detail`): Fine at 1:50
and larger, Coarse below (1:75 and 1:100 draw Coarse). A view template's
`plan_symbols` is `by_scale` unless it names a detail, so an add-on's
template can ship Fine (or Off) for its trade. In a frame whose detail
is not `off` and whose camera is a plan (looks down within 1°):

1. The capture (`sheets/redraw/capture.rs`, R1's hook) notes every template
   copy its walk enters. When the walk ends it asks
   `plan_symbols::place` for each copy's symbol at the frame's detail.
   With a section plane, only copies the plane crosses draw a symbol (the
   doors and windows of the storey being cut, not those above or below);
   without one, every copy does.
2. For those copies, the parts whose key matches `hides` draw **no
   lines** and **no cut**: their faces the section plane crosses are left
   out of the hidden-line input, so a closed leaf leaves no cut rectangle
   in the opening; faces wholly below the plane stay and still occlude.
3. The symbol's lines, transformed by the copy's world placement, are
   projected like the drawing and appended to the frame's `Drawing` as
   `KIND_SYMBOL` rows (`KIND_SYMBOL_MEDIUM`, `KIND_SYMBOL_CUT` for the
   other pens) with the copy's tag, so tag styles and DWG layers follow
   tags. The page paints them with the edge, profile or cut pen, over the
   projection; PDF, SVG and DXF exports read the same stored drawing.

Elevations, sections and 3D views ignore symbols. The model viewport's
cut overlay of a selected opening (`live/cut_display.rs`) draws the fill's
plan symbol, and the place tool previews the symbol of the copy being
placed (`tools/place_group.rs`, `plan_symbol` from the adapter). A *View ›
Plan symbols* toggle for every copy in a plan camera is left for later.

### 2.3 Migration out of `hosted_openings.rs`

- `HostRole.symbol`, `LEGACY_ROLES`' symbol column, `symbol_of` and
  `symbol()` are deleted, and links (`ext.wall_host`) no longer carry a
  `symbol`. The hosted role keeps `hosts`, `sill`, `offset` (geometry, not
  trade).
- `addons/doors-windows-generic` is the **openings add-on** 2.0.0
  (`requires.features` `template.plan_symbol.v1`, `items.v1`): its door
  has a Fine part (the open leaf and its 90° arc, mirrored by `hand`,
  flipped by `swing`) and a Coarse part (a line across the opening), both
  hiding `leaf` and `handle_*`; its window a Fine part (two glass lines per
  light, the mullions' outlines) and a Coarse part, hiding `glass` and
  `mullion*`. It ships *Door schedule* and *Window schedule* as pack items.
- **Files from today** whose templates' host role says `symbol: swing |
  sash` and which have no plan symbol part: on open (and on install), the
  template gets a generated part (`live/presets.rs` `migrate_symbols`, the
  shapes `symbol()` drew, as data over the box parts' extent) and the role
  forgets the word. `import-defaults.json` names no symbol. After this,
  `rg -i "swing|sash" rust/` finds only that migration's table.
- Imported .rfa families and plain groups classed as doors carry no
  template, so they draw no symbol.

---

## 3. Background redraw

### 3.1 What a frame's drawing depends on

`FrameKey = hash(scope_seq, camera, cut, crop, template_rev, hand, style
key, symbol detail)`. `scope_seq` is not `scene.version` (bumped by every
step): it is the last history revision whose feed step touched something
**inside the frame's scope**. `sheets/redraw/scope.rs` subscribes to
`DocumentHistory` (`doc/history.rs`, `subscribers`, `publish(step)`), reads
each feed `Step` (`doc/feed.rs`: meshes, placements, materials, tags,
records, scene fields), and tests the changed placements' world boxes
against an R-tree of frame scopes (crop × view depth; a few hundred
entries). Linked sources come in through `mount_changes.rs` cursors, as
the resident view consumes them (shared-links §3). Tag visibility, style
and section-plane edits stale every frame that uses them. A feed gap (more
than the 256 kept steps, `feed_since`) stales all frames of the model.

The cached product is today's `sheets/drawing.rs` `Drawing` (segments,
world endpoints, kinds, source rows, tags), plus cut fills, symbol rows
and each hand anchor's resolution, held as `FrameCache { key, drawing:
Arc<FrameDrawing> }` per frame key. PDF, SVG, the native page and DWG all
read it; export stops re-running HLR (`sheet_frames/export.rs`).

### 3.2 Scheduling

- **One redraw queue per window** (new `built_render/src/sheet_redraw.rs`),
  ordered: frames on the sheet in front, then sheets visible in the
  register, then the rest by number. It runs whether or not the Sheets
  workspace is shown, so a sheet is current when you open it.
- **Two phases per vector frame.** *Capture* runs on the model thread under
  the GIL, as `sheet_frame_geometry` does today, but **chunked per
  prototype with a 4 ms slice per UI frame**, so a big capture spreads over
  frames instead of blocking one; a history step between slices restarts
  the capture, so a drawing never mixes two model states. *Draw* (`hlr_drawing` → `drawing()`,
  already GIL-free and rayon-parallel) runs on a worker through
  `window_job.rs` `WindowJob.submit`, and its result is delivered back on
  the window's loop. Phase 2 of R1 reads triangles and edges from the
  store's immutable columns instead, which removes the capture slice.
- **Raster frames** (shaded, perspective) need the GPU: they stay one per
  UI frame on the render thread (`sheet_frames/mod.rs` `render`), but are
  queued by the same scope test instead of `_auto_render_stale`.
- **Drop stale.** A result whose `FrameKey` no longer matches is dropped
  and the frame requeued.
- **Settle.** A frame is queued once; a change touching it starts the
  capture 300 ms after the last such change, so a Move drag never fires a
  redraw.
- **Status while running.** The frame keeps its previous drawing with the
  *Out of date* chrome (an amber corner, never ink); the activity capsule
  (`dialogs_host.rs` `Job`) shows *Redrawing 3 views* past 1 s, cancellable.
- **Issued sheets are frozen.** A frame on a sheet whose latest revision
  is issued is still redrawn into the cache (so *Changes since P02* can
  list and show it), but **the paper shows the issued drawing** until a new
  revision is started: *Start P03* in the inspector or Changes drawer, or
  the first hand edit on that sheet, which asks once. Exporting an issued,
  unchanged sheet uses the kept PDF.
- *Update view* stays as *Redraw now* (skips the settle).

### 3.3 Cost at ride scale and budgets

The ride (91k groups, 14M placed faces) is the target. A plan's HLR cost
is dominated by triangles in the crop box and by edge count. Budgets
(release, M5 Max, `BUILT_PERF=1` tests on the ride and the synthetic
2M-face fixture):

| Case | Target |
|---|---|
| A model step touching no frame's scope | < 0.2 ms over today (scope test only) |
| Scope test for one delta against 200 frames | < 0.1 ms |
| Capture on the model thread (phase 1) | ≤ 4 ms per UI frame, chunked per prototype; 0 after phase 2 |
| Garage-scale plan (≈ 20k triangles) redraw on the worker | < 50 ms |
| Ride storey plan (estimate ≈ 1.5M triangles in crop) | < 2 s on the worker, previous drawing shown meanwhile |
| Generate set of 40 sheets / 80 views on the ride | first sheet in front < 3 s; all views < 60 s in background; UI stays < 16 ms per frame |
| Memory per cached frame | < 30 MB (segments as f32 paper mm plus world f64 for anchors) |

No sheet or HLR budget exists today; these are new tests in
`tests/test_sheet_redraw_budgets.py`. The ride row is unmeasured (this lane
does not load the ride): R1 times `drawing()` on one ride storey first, and
if it is over 2 s, draws instanced definitions once per value set and
places them by transform, testing occlusion only inside their boxes.

### 3.4 Content stamp

`sheets/status.rs::content_stamp(sheet) = hash(item fields, gen outputs,
FrameKey of each frame, schedule row hash)`. It is what an issue records in
`revisions[].drawn` and what *Changed since* compares.

*Built in S1.* The stamp hashes the sheet's printed fields, every item's
fields (not uid, lock, group) and each frame's drawing: a vector drawing
canonically (segments quantized to a micrometre of paper, ends ordered, the
set sorted, fills likewise), so the same model drawn again after a reopen
or by another thread split stamps the same. A shaded (raster) view is
stamped by its fields and the model changes known to reach it while frozen
(pixels are not compared): after a reopen an edit it shows is caught again,
but a change made through an unexplained version bump (no history step) is
not. Schedule row hashes join when K2 places schedules.

---

## 4. Schedules

### 4.1 The Library item (new kind `schedules`)

```jsonc
{"format": "built.schedule", "v": 1, "name": "Doors",
 "lists": "class == 'IfcDoor' and not tag has 'Demolition'",   // condition (templates §2.1)
 "scope": {"linked": true},                                      // include linked sources
 "rows": "copy",                                                 // copy | type
 "columns": [
   {"key": "mark", "title": "Mark", "field": "copy.name", "sort": "asc", "total": "count"},
   {"key": "type", "title": "Type", "field": "type.name"},
   {"key": "w",    "title": "Width", "field": "param.W", "unit": "mm"},
   {"key": "host", "title": "Host",  "field": "host.copy.name"},
   {"key": "fire", "title": "Fire",  "field": "pset.Pset_DoorCommon.FireRating"},
   {"key": "area", "title": "Area",  "field": "qty.area_m2", "total": "sum"},
   {"key": "sym",  "title": "Swing", "field": "symbol.name"}],
 "group": ["type"], "footer": {"count": true, "totals": true},
 "split": {"rows": 20}, "text": {"size_mm": 2.1, "style": "<styles id>"}}
```

`field` grammar: `copy.name`, `type.name`, `template.name`, `param.<key>`,
`role.<key>.copy.name` (what a role took), `host.*` (the hosted role),
`storey`, `tag`, `class`, `pset.<set>.<prop>`, `ifc.<attr>`,
`qty.<column of quantities_csv>`, `record.<path>`, `symbol.name` (the
plan symbol part's *Schedule name*). Fields name parameters by
key, so a door pack and a steel pack ship their own schedules as data.

### 4.2 Rows

`built_core/src/schedules/rows.rs::rows(model, schedule) -> Table`:

1. **Candidates**: every placed element (template copies, plain groups with
   a record), walked as `core/bim.py` `_placed_groups` walks them, which
   already descends into link wrappers' installed children. Rows under a
   link are marked with `model/links.rs` `linked_ancestor` and their
   occurrence path (shared-links §2), and dropped when `scope.linked` is
   false. The condition is compiled once (`expr::Condition`) against
   `MapFacts` from the record (class, tags, storey, type, parameters).
2. **Cells**: each column resolves to `Cell { value, unit, source }`
   where `source` says where an edit would go (§4.3).
3. **Rows**: *each copy* = one row per element; *each type* = rows grouped
   by `(template uid, type id)` with a count column, and differing values
   shown as *varies*. Grouping, sort (stable, natural order for marks),
   footer count and totals by column.
4. **Quantities** come from the takeoff (`core/bim.py`
   `collect_objects`/`object_quantities`) only when a `qty.*` column is
   present, read through its per-definition memo; record and parameter
   columns never touch geometry.

A row hash per row feeds the content stamp. A schedule is stale when a feed
step touches a placement or record in its candidate set, a placement of a
class its condition names, or a preset (template) its rows use; it is
recomputed on the model thread (no geometry) within the settle delay.

### 4.3 Editable cells

Each cell's `source` is one of:

| Source | Edit goes to | Shown |
|---|---|---|
| `copy_value` (an Each-copy parameter, the copy name, a pset value on the copy) | the copy | blue |
| `type_value` (a parameter whose key is a type-table column, `component.rs` `columns(t)`) | the **type row**: the popover says *Changing it changes the type D 900 × 2100: n copies follow* | blue, *a type value* |
| `formula` (`component.rs` `formula(d)` is true) | not editable; the popover names the formula and offers *Edit template* | grey |
| `computed` (quantities, host, storey, count) | not editable | grey |
| `linked` (an element of a linked source) | not editable here; *Open source* | grey with link mark |
| `varies` (each-type row whose copies differ) | not editable | italic |

The source comes from `component.rs` `component_info` (`type_values`,
`copy_values`, their `computed` and `custom` flags), never guessed by the
schedule. An edit is one History step through the commands the inspector
already uses: parameters and type values through `component_set(history,
[placement], {key: value})` (the inspector's *Type values* and *This
copy*), names through the rename command, pset values through
`core/record_inspector.py` `edit` (`SetRecordCommand`). Undo, the journal
and the change feed behave exactly as for an inspector edit. A cell on a
Repeat copy goes through `live/driven.rs` `Edit::SetValues`, as the
inspector does. After the
step the schedule's rows recompute; a row may move (sort) and the selection
follows its element key. A value outside a parameter's `limits` or a
choice not in `choices` is refused in the popover with the limit named.

### 4.4 On a sheet

`TablaItem` (new composition record): `x_mm`, `y_mm`, `schedule` (Library
id or model copy key), `part` (index of the split part), `gen`, `col_widths`
(hand). Its display list is drawn by `sheets/items_e.rs::schedule_ops`
(text and rules through `paint::Painter`), so PDF, SVG and DWG get it for
free. A split schedule makes `part` 1…n frames, on the same sheet or, for
rule `fill`, on the next numbered sheet. Adding the kind touches
`file_sheet.rs` `ITEMS`, `sheets/model.rs` `ItemKind`/`LISTS`,
`sheets/display.rs` `paint`/`size`, `schema.json` and the rail
(`sheet_workspace/tools.rs` `RAIL`). `deliveries_host.rs` `place_schedule`
then places a `TablaItem` instead of text rows.

*Built in K2* (`sheets/items_e.rs`). A `TablaItem` (list `schedules`)
names the model's Library schedule by id (one from elsewhere is kept in
the model in the placing step) or holds a fixed table (`rows`, header
first: Deliveries' junction tables). The parts of one placed schedule
share a `chain` and are numbered by `part`: each shows the lines the
earlier ones leave (title on the first, "(continued)" after, the header
on each, the totals where the lines end; a group label never ends a part;
parts with the same number show the same lines, a copied sheet). Placing
fits the first frame to its lines and makes as many parts as needed,
beside it while they fit inside the margin, then on new sheets made like
it (same paper, border, title block). A part that cannot show every line
says so as chrome and offers *Continue on another frame*. The pens and
type come from the sheet's title block at placement (`line_color`,
`text_color`, `line_mm`, `border_mm`), then are the item's own.

Tables are kept per chain in the core and made on the model thread: a
window's redraw tick calls `sheet_schedules_sync` with its history; a feed
step that names a listed element or host, adds or removes a placement,
changes a tag the table reads, or changes plugin data (a Library edit)
makes the table stale, and it is made again 300 ms after the last such
step (*Out of date* meanwhile, an amber corner, never ink). Without a
window (a script, an export) a table is made when the model's content
version moved. An issue keeps each part's slice in the sheet's receipt
(`schedule:<uid>`); a frozen sheet shows it until its next revision, and
the current table is still made, so the part and the sheet say *Changed
since P01*. The content stamp hashes each part's current slice. The
inspector shows the schedule's state, its Linked files and Source column
options (the schedule's own `scope`, owner Q4: every sheet showing it
follows), *Update now* and *Show in Library*; a double-click on a cell
opens the value with its reason and, for a type value, where it goes, and
runs K1's `schedule_cell_set` (one undo step).

---

## 5. DWG out with LibreDWG

### 5.1 Pipeline

DWG = **our own DXF R2000 (AC1015)**, written in Rust, converted by
LibreDWG's `dxf2dwg --as r2000` as a cancellable child process, the same
satellite pattern as the reader (`built_render/src/dwg_process.rs`
`DwgConverter`, `built_core/src/dwg_bridge.rs`, binary lookup in
`formats/module_state.rs`). Writing DXF ourselves keeps the mapping in
Built and testable with `dxf_ascii.rs`; LibreDWG only re-encodes. The
converter is told the output version explicitly; a conversion error or a
missing binary fails that output of the delivery with the converter's log,
never the other outputs.

New `built_core/src/sheets/dxf2000.rs` writes one file per sheet. The
existing `sheets/dxf.rs` (R12 LINE/SOLID/TEXT of one view, model units)
stays for the *Drawings · DXF* output.

### 5.2 Mapping

| Built | DWG/DXF R2000 |
|---|---|
| Sheet | One file; its **paper space layout** named by the sheet number, page size from the paper, units mm |
| View frame | A **VIEWPORT** in paper space onto model space, at the frame's scale and crop; the frame's linework is written in **model space**, each view offset by a fixed per-view origin so views never overlap (a viewport per view) |
| Linework (`Drawing` rows) | LINE / LWPOLYLINE (collinear runs joined), on the layer of the row's **tag**, named as the DXF export names them today (`view_dxf.rs` `dxf_groups_by_layer`: the tag's label, `-CORTE`, `-PERFIL`, `-OCULTAS` per kind), but keyed by tag key so a renamed tag keeps its layer; pen class → layer lineweight; hidden rows → `HIDDEN` linetype |
| Cut fills and hatches | HATCH, solid or pattern (the style's hatch pattern by name where it is a standard ANSI/ISO pattern, else user-defined lines), associative off |
| Plan symbols | **BLOCK** per (template uid, value key, detail) + **INSERT** per copy, so a door symbol is one definition |
| Generated and hand dimensions | DIMENSION (linear, aligned, angular, radial) with a rendered anonymous block (`*D`), text overridden only when the person typed it |
| Text, labels, field tags, title-block fields | TEXT (one line) / MTEXT (wrapped), font mapped to a shipped SHX name or `Arial` TTF style |
| Schedules | Text + LINE grid in paper space, exactly as the PDF (no TABLE entity) |
| Title block, borders, scale bar, north, images | Paper space entities; images as IMAGE with the file beside the DWG |
| Issued revision | Header `$PROJECTNAME`, custom properties `SHEET`, `REV`, `ISSUE`; file name `A-101_P03.dwg` |

### 5.3 Spike (scratchpad, not committed)

LibreDWG 0.15 (Homebrew bottle, unpacked locally, not installed): an
ezdxf-written R2000 DXF with layers and lineweights, a block and INSERT,
solid and ANSI31 hatches, a rendered linear DIMENSION, TEXT, MTEXT and a
paper-space layout with a VIEWPORT converted with `dxf2dwg --as r2000` and
read back with `dwg2dxf`: **every entity, layer, lineweight and block came
back** (warnings: an undefined `VIEWPORTS` layer and `DIMBLK` name, both
our writer's to define). A stress file of 100k LINE, 2k HATCH and 1k TEXT
(17.6 MB DXF) converted in **0.45 s** to a 5.5 MB DWG and read back with the
same counts. Not checked: opening in AutoCAD, BricsCAD or ODA viewers
(LibreDWG's writer is still marked experimental upstream), which is the
release gate in slice D2.

### 5.4 Licence and packaging

LibreDWG is GPL-3.0-or-later, as Built, and runs as a separate program.
`vendor/libredwg/SOURCES.md` ships `dwg2dxf` only (Linux 0.14.8580 in git,
Windows and macOS 0.14.8597) and says `dxf2dwg` is not included. Add
`dxf2dwg` from the same builds and pin every platform to one release (0.15
or newer, sha256 in SOURCES.md). SOURCES.md names `release-macos.yml` and
`build-windows.yml`, which are not in `.github/workflows/` (only
`built.yml`), so slice D2 adds the LibreDWG build steps to Built's own CI.
`packaging/native.spec` and the Flatpak recipe list the extra binary; the
About box's third-party list names it.

---

## 6. The in-place UI (option A) on existing surfaces

| Board | Surface | Where in code |
|---|---|---|
| Register (number, title, status, rev; set → sheet → views/schedules) | the Sheets dock's flat list becomes a tree (`kit::tree`); columns No., Title, Status, Rev; a *changed since* banner on top; *Generate set…* beside + | `built_render/src/ui/sheets.rs` (`sheets_dock`, `list_place`), rows from `sheet_workspace/workspace.rs` `sheet_rows` (today *name · paper · n items*) |
| Sheet record, revisions, *Made by*, *Issue…* | Sheet inspector | `built_render/src/sheet_inspector.rs` `sections`/`edit`; `ui/sheets.rs` `sheet_rows` |
| Generate set (rules, ghost pages) | bottom **drawer**, ghost pages drawn on the desk as chrome | `ui.rs` `DrawerMode` gains `SheetSet`, `Changes`, `Columns`; `place_form` stops refusing the drawer while sheets show (`ui.rs` ~1056) for these modes; new `sheet_workspace/generate.rs`; ghost paint in `sheet_page.rs` |
| Changes since Pnn (redrawn / kept / lost, P02/Now) | bottom drawer; changed regions as chrome boxes on the paper | new `sheet_workspace/changes.rs` |
| View template rules with Follow | inspector of the selected frame | `sheet_inspector.rs` (frame section). *Built in S2:* a *View template* section: Template (None, the model's, other libraries'), Shows (the targets of its kind), Cut height (plans), *Set here* (the hand values), *Follow <field>*, *Follow all*, *Update template from this view*, *Stop following*; a view following none offers *Save as template*. A driven field typed in the rows above is held by hand. On an issued sheet each asks once (Q3) |
| Schedule frame, cell popover, Columns drawer | inspector + drawer; double-click a cell opens the popover | new `sheet_workspace/columns.rs`; `sheet_page.rs` hit test per cell |
| Plan symbol editing | the template editor (templates §4) on the plan plane | `inspector/template.rs`, `inspector/parts.rs` |
| DWG in Handover | Deliveries form: output *Drawings per sheet · DWG* | `delivery_form.rs` `PACKAGE_OUTPUTS` (fixed length 7 → 8), `validate`; `formats/delivery/package.rs` `Package::write`; `readiness.rs` |
| Lost annotations | Problems list, Handover check | derived source (§1.6), heading in `built_types/src/problems.rs` |
| Redraw progress | activity capsule | `dialogs_host.rs` `Job`, `ui/activity.rs` |

*Built in G1 (minimal UI; the drawers are U2):* the Sheets dock's *Sheet
set* row (*Generate set…*: the Library's Set recipes when it holds any,
whose *Generate set* makes the pages, else the plain recipe; *Update
<set>* and *New set…* once the model has one); the sheet inspector's Record
shows the set's name and *Made by* in words (`Plans · Ground`) and offers
*Update set*. Each run says what it did in a notification and shows its
first new page.

*Built in U1* (`sheet_workspace/register.rs`, `ui/sheets.rs`,
`sheet_inspector.rs`). The dock is the register: *Sheets n*, *Generate
set…*, + and ⋯ (the sheet's operations and its Export) over a filter
(number, title or view; *Waiting for something*, *Made by hand*), a banner
per thing that waits (*n sheets changed since P02 · Show ›* opens the next
one; *<set>: n new pages to make · Update ›* from `sheet_set_pending`, a
dry run of the recipe's plan cached by model version), the column heads
No. / Title / Status / Rev, then each set (its pages, then the pages it
leaves out, greyed) and *Not in a set*. A sheet row shows its short status
(*Changed*, *Updating*, *Lost n*, *Missing*, *Hand*; the sentence as its
tip) and its last issued revision; the current one is open on its views
and schedules. A click on a sheet opens it, and on the sheet in front shows
its record whatever was selected; a click on a view selects it (opening its
sheet first). The record: number, title, paper and orientation as one
choice, the title block (*Select ›*, or *None* with *Add title block*,
*Title blocks…*), *Revisions* (P01… with purpose and date, the open or
waiting one in amber, *Issue P03…* or *Start P03* at the caption), *Made
by* in a sentence (`sheet_made_by_parts`) with *Update set*, then *Page*.
A view following a template shows the board's order: Template, *n views
follow it · Edit ›*, its target, Scale, Cut height (mm), Style, hidden
tags; a value held by hand has an amber edge and *Follow*; *Annotation
rules* (Dimensions as chips that change the template, one step; tags, room
labels, plan symbols, crop); then *On the sheet*.

Every action is a core-protocol command first (`sheet_set_generate`,
`sheet_set_update`, `sheet_issue`, `sheet_rev_start`, `frame_follow`,
`frame_set_hand`, `schedule_cell_set`, `schedule_place`), so the agent
bridge and tests drive them without the UI.

**C overview later.** *Fit all sheets* on the desk lays pages in rows by
rule from the cached `FrameDrawing`s (thumbnails rasterised once per
content stamp). It needs no data change; it is a later slice (U4).

---

## 7. Performance summary

The budgets in §3.3 cover redraw. Others:

| Case | Target |
|---|---|
| Register tree, 200 sheets, status for all | < 2 ms per frame (status cached by content stamp) |
| Generate set preview (ghost pages, no drawing) | < 50 ms for 40 pages |
| Schedule of 2,000 rows, no `qty.*` column | < 20 ms |
| Same with `qty.*` on the ride (takeoff memo warm) | < 300 ms; cold takeoff in background with *Counting…* in the cell |
| Cell edit to updated schedule | < 50 ms over the parameter edit itself |
| DWG of one A1 sheet with 200k segments | < 2 s write + convert |
| Issue of 40 sheets (kept PDFs) | < 10 s, in background with progress |

---

## 8. Implementation slices

**Fmt** marks slices that change the file format (unreleased: migrations
only, no guards). Lanes: 2 Claude + 1 Codex. Slices in one wave own
disjoint files.

| # | Slice | Size | Owns (files) | Needs | Fmt |
|---|---|---|---|---|---|
| S1 | **Sheet record**: number, title, set, made_by, revisions, `lamina` migration, title-block record fields, issues with kept PDFs, `status()`, `content_stamp()` | M | `sheets/composition/{schema.json,records.rs,fields.rs}`, `sheets/model.rs`, `file_sheet.rs`, new `sheets/{status,issues}.rs` | — | yes |
| R1 | **Redraw engine**: scope R-tree on the history feed and mount cursors, `FrameKey`, queue, chunked capture, worker draw via `WindowJob`, `FrameCache`, drop-stale, raster frames queued by scope; export and page read the cache; a `CaptureFilter` hook for P1 | L | new `built_render/src/sheet_redraw.rs`, new `sheets/redraw/{scope,cache}.rs`, `sheets/geometry.rs`, `sheet_frames/{mod,geometry,export}.rs`, `sheet_workspace/workspace.rs` (`before_frame`, `_send_contents`, `_auto_render_stale` only) | — | no |
| L1 | **Library kinds and pack items**: `recipes` and `schedules` in `KINDS`, empty providers, pack format 2 `items` read, verify, install, build | S | `library_store.rs`, `library_host.rs` (`PROVIDERS`), `library_host/destinations.rs`, `live/pack.rs`, `scripts/build_addons.py`, `addons/README.md` | — | yes |
| K1 | **Schedules core**: field grammar, candidates incl. linked, rows, group, sort, totals, cell sources from `component_info`, `schedule_cell_set` via `component_set` / `record_inspector.edit`, staleness from the feed, provider | L | new `built_core/src/schedules/{mod,fields,rows,edit}.rs`, new `library_host/schedules.rs` | L1 | yes |
| S2 | **View template v2 and Follow**: v2 fields, v1 read, frame `template`/`hand`/`target`, camera and cut from target, resolved frame fields, `frame_follow`, `frame_set_hand` | M | `library_host/views.rs`, new `sheets/template.rs`, `sheets/camera.rs`, `sheet_frames/mod.rs` (`frame_scene` only, after R1) | S1, R1 | yes |
| P1 | **Plan symbol core**: `plan_symbol` content key in `checked_parts`, `recipe_parts`, `content_labels`, `Compiled::new`, `part_field`; `ext["built.part"]` on parts; `live/plan_symbols.rs`; `sheets/symbols.rs` behind R1's hook; cut overlay and place preview switched; `hosted_openings` symbol code deleted; migration of `symbol:` roles and `import-defaults.json`; openings add-on 2.0 with symbols and door/window schedules | M | `live/component.rs` (those fns), `live/template.rs`, `live/template/session.rs` (`part_field`), new `live/plan_symbols.rs`, new `sheets/symbols.rs`, `hosted_openings.rs`, `live/cut_display.rs`, `tools/place_group.rs`, `live/presets.rs`, `resources/components/import-defaults.json`, `addons/doors-windows-generic/` | R1, L1 | yes |
| K2 | **Schedule on sheet**: `TablaItem`, `schedule_ops`, split parts, rail entry, cell hit test, `place_schedule` switched | M | `file_sheet.rs` (`ITEMS`), `sheets/model.rs` (kind), `sheets/display.rs`, new `sheets/items_e.rs`, `sheet_workspace/tools.rs`, `deliveries_host.rs` (`place_schedule`), `sheet_page.rs` (hit test) | S1, K1 | yes |
| G1 | **Set recipes and Generate**: recipe provider, `targets.rs` (storey, façade, plane, schedule), sheet sets in `ext`, generate/update with `gen` keys, `left_out`, anchors and re-anchoring, lost as a derived Problems source and Handover check; `SectionPlane.elevation` | L | new `sheets/sets/{recipe,targets,generate,anchor}.rs`, new `library_host/recipes.rs`, `model/section_layer_fills.rs` (flag), `built_types/src/problems.rs`, `readiness.rs` | S2, R1, L1 | yes |
| U1 | **Register and inspectors**: dock tree with No./Title/Status/Rev, banner, sheet record + revisions + Made by + Start Pnn, frame template rules with Follow | M | `ui/sheets.rs`, `sheet_inspector.rs`, `sheet_workspace/workspace.rs` (`sheet_rows`, after R1) | S1, S2 | no |
| D1 | **DXF R2000 sheet writer**: paper space layout, viewports, layers by tag key, LWPOLYLINE, HATCH, BLOCK/INSERT for symbols, DIMENSION, TEXT/MTEXT, schedules | M | new `sheets/dxf2000.rs` | R1, P1, K2 | no |
| U2 | **Drawers**: `DrawerMode` SheetSet, Changes, Columns; Generate with ghost pages; Changes with P02/Now (kept PDF) and Issue; Columns and the cell popover | L | `ui.rs` (`DrawerMode`, `place_form`), new `sheet_workspace/{generate,changes,columns}.rs`, `sheet_page.rs` (chrome overlays, after K2) | G1, K2, U1 | no |
| P2 | **Plan symbol editing**: draw a symbol part with Line and Arc on the plan plane in the template editor, `=` values, Coarse/Fine, Hides, Mirrored | M | `inspector/parts.rs`, `group_edit.rs`, `tools/adapters/dimension_tool_api.rs` (plan-plane values) | P1 | no |
| D2 | **DWG output**: `dxf2dwg` write mode, delivery output *Drawings per sheet · DWG*, CI builds of LibreDWG on all platforms, packaging, About | M | `dwg_process.rs`, `dwg_bridge.rs`, `formats/module_state.rs`, `delivery_form.rs`, `formats/delivery/package.rs`, `vendor/libredwg/`, `packaging/*`, `.github/workflows/built.yml` | D1, G1 (readiness) | no |
| U4 | **C overview**: Fit all sheets, rows by rule, thumbnails per content stamp | M | new `sheet_workspace/overview.rs`, `sheet_page.rs` (overview mode) | U2 | no |

Waves, 2 Claude + 1 Codex: **W1** S1 (Claude) ‖ R1 (Codex) ‖ L1 then K1
(Claude) → **W2** S2 (Claude) ‖ P1 (Codex) ‖ K2 (Claude) → **W3** G1
(Codex) ‖ U1 (Claude) ‖ D1 (Claude) → **W4** U2 (Claude) ‖ P2 (Claude) ‖ D2
(Codex) → **W5** U4. R1 and G1 are the long poles and go to Codex. Within a
wave no file has two owners; `sheet_page.rs`, `workspace.rs` and
`sheet_frames/mod.rs` change in a later wave than their first owner. Each
slice adds its core-protocol commands to `docs/core-protocol.md`.

**Tests each slice adds**

| # | Tests |
|---|---|
| S1 | today's sheets open numbered from `lamina`; status cases from fake stamps; an issue appends, keeps a PDF, never renumbers; title-block fields from the record |
| R1 | a step outside every scope queues nothing; stale results dropped; cached drawing equals today's `drawing()` (`test_hlr_parity.py`); export makes 0 HLR calls; a plan redraws after a wall move without *Update view*; §3.3 budgets |
| L1 | a pack with schedule and recipe items builds, verifies (a bad hash refuses all), installs all or none |
| K1 | rows, grouping, totals; linked rows read-only; a type cell edit is one undo step; formula and out-of-limit edits refused; a Repeat copy edit uses `SetValues`; 2,000-row budget |
| S2 | v1 opens as v2 with the right kind; a hand value survives a template edit; Follow restores; resolved and hand-set frames print the same PDF |
| P1 | Fine shows the symbol not the leaf, Coarse the opening line, Off the projection; mirror; occlusion unchanged; a today file with `symbol: swing` keeps its swing (image diff); existing symbol tests (`test_hosted_role.py`, `test_council_components.py`, `test_library_sheet.py`, `place_group.rs`, `library_collections.rs`) move to the add-on; no `swing`/`sash` in `rust/` outside the migration |
| K2 | split continues on the next sheet; schedule PDF equals its paint ops; cell hit test returns the element key |
| G1 | Generate is one undo step; a new storey adds a page on Update; a hand-deleted page stays left out; a moved generated dimension keeps its offset; an erased anchor point gives a lost item on the paper, in Problems and in the Handover check |
| U1, U2, P2 | window tests on lived-in state (many sheets, a missing title block, a small window) for each board state, ⌘Z after each |
| D1 | `dxf_ascii.rs` reads our R2000 back: layers per tag, one block per door value set, dimensions, one viewport per frame; ezdxf audit clean (test-only) |
| D2 | `dxf2dwg` → `dwg2dxf` keeps counts; cancel kills the child; a missing binary fails only the DWG output; manual gate in a real DWG reader (§9 Q1) |

---

## 9. Open questions for the owner

Each has a recommendation.

1. **Which DWG reader must accept our files before release?** LibreDWG's
   writer is experimental upstream, and the spike could only check it
   against itself. *Recommended: name one reader your recipients use; D2's
   gate is that it opens every sheet of a generated set without a repair
   prompt.*
2. **What a "façade" is for elevations.** *Recommended: the four sides of
   the model's bounding box by default, and any elevation plane you place
   (a section plane marked as elevation) replaces them.*
3. **Issued sheets and new revisions.** When you edit an issued sheet's
   paper by hand (move a view, add a note), should that start the next
   revision silently or ask once? *Recommended: ask once per sheet.*
4. **Schedules over linked sources.** Should a schedule include elements of
   linked files by default? *Recommended: yes, read-only, with the source
   named in a column you can hide.*
5. **Where is an issued drawing kept?** *Recommended: the PDF
   page of each issued sheet inside the model archive (a few hundred kB
   per sheet), so compare works offline and the file is the record.*
6. **Default plan symbol detail.** *Recommended: Fine at 1:50 and larger,
   Coarse at 1:100 and smaller, as a view template default the add-on can
   override.*
