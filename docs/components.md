# Components with types and parameters

UX pass 8 (boards A–E), owner decisions of 2026-12-02. A **component** is
any reusable object. Doors and windows are examples, not cases: the engine
knows parameters, types, parts, stretch planes and mapping data, never a
trade. Trade and product content ships as CC0 add-ons in `addons/`.

## 1. One concept

A parametric component is a **template with no required roles**: a preset
row of primitive `component`, in the junction detail's format
(docs/junctions.md §2.5–2.6). Its `params` are the detail's parameters
(`key`, `name`, `expr`, `unit`, `limits` with `range` or `list`, `prompt`),
with a `kind`: `length`, `count`, `number`, `choice` (with `choices`),
`material` or `text`. Numbers resolve with the junction expression engine
(`live/expr.rs`: `min`, `max`, `floor`, `round`, `clamp`, `pick`…); cycles
are refused when the template is checked (`Preset::check`). The component's
own placement is the frame; a host (anything placed into or onto another
object) is an optional role, `values.roles.host`, never a door feature
(§2a).

| Template field | Meaning |
|---|---|
| `values.params` | the parameters (above) |
| `values.contents` | parts sized from parameters: `{key, name, box: {size: [x, y, z], at: [x, y, z]}, material, when, repeat: {count, step: [dx, dy, dz]}}`, every number an expression (mm, component frame, z up) |
| `values.master` | the uid of a kept definition: drawn or imported geometry the stretch planes move |
| `values.stretch` | stretch planes: `{param, at: [x, y, z] mm, normal, saved, side: "far" \| "both"}`. What lies beyond the plane moves by `value − saved` along the normal (both sides: half each way). A child entirely on one side moves by its transform and stays shared; one the plane crosses gets its own mesh |
| `values.ifc.map` | mapping data (decision 6): `{from: param, to: "Pset_X.Prop" \| "Attribute", on: "type" \| "occurrence", values: {choice: enum or value}, unit: "m"}` |
| `record` | the class and record defaults (`IfcDoor`, `IfcFurniture`…) |
| `types` | a type table (docs/general-base.md, Types): one row per type |

`when` (Show when) is a condition in the same grammar, shared with junction
contents (`expr::condition`): comparisons (`==`, `!=`, `<`, `<=`, `>`,
`>=`) of number expressions, or of a choice parameter with a quoted text
(`drawer == 'Left'`), joined by `and`, `or`, `not` and parentheses. A bare
expression is true when not zero. Junction contents switch the same way
(`stiffeners != 0`, `bolts >= 4 and gap > 10`); details saved with the
older bare on/off form (`"when": "stiffeners"`) are read as
`stiffeners != 0` and saved so (models, packs, the bundled details).

## 2. Type values and This copy (decision 2)

A parameter that is a column of the type table (by `drives`, else by the
same key) is set by the type; every other parameter is set per copy. There
is no Type/Instance flag. A column edited on a copy is **Custom** ("from
1800"), as for profile types; Revert clears the edit; Save as type… adds a
row to the template's table and moves the copy onto it.

A placed copy carries `ext["built.component"] = {preset, rev, type,
values, key}`. `values` holds only what the copy sets itself (its per-copy
parameters and its Custom edits). `key` hashes the template, its revision
and the resolved values at 1 µm: copies with equal values share one
definition. Templates live in the model's registry (`components`), filed
by the place step, so a file opens anywhere with its components.

| Verb (`built_core.command_protocol`) | One History step |
|---|---|
| `component_copy(scene, template, type_id, values)` | a detached copy to place (the Library's Place) |
| `component_set(history, placements, values, type_id, set_type, keep)` | values (null clears an edit), another type (`keep`: keep the Custom edits) |
| `component_template_set(history, template)` | file a new revision and re-evaluate every copy |
| `component_make_parametric(history, placement, template=None)` | Make parametric…: the definition becomes the kept master; Width, Depth and Height from its bounding box with a stretch plane each; its current size the first type, so placed copies do not change |
| `component_info(scene, placements)` | the inspector's data |
| `component_try(template, type_id, values)` | Try values: range ends of every parameter, every choice, every type; each failure names the part and the limit ("Rail: width -100 mm") |
| `family_swap(history, placements, source)` | another type of an imported family |
| `component_template_set(history, template, placements, type_id)` | Save as type…: the new row and the copy moved onto it, one step |
| `component_swap(history, placements, item, type_id=None)` | Swap component…: another item, values carried by key (below) |
| `component_swap_preview(scene, placement, item)` | what a swap would carry and lose, shown before it |
| `component_stretch_plane(history, placement, point, normal, side, param=None)` | the stretch-plane tool's click (below) |
| `component_drive(history, placement, part, field, expr=None)` | Drive from… on a recipe part's number (§2b) |
| `set_hosted_detail(history, placement, detail)` | another hosted detail for a hosted copy (§2a) |

A hosted copy's opening follows its new size in the same step (the link's
outline is re-read and the wall re-cut, as `refresh_hosted` does for typed
members).

**Swap component…** (board C3) lists every other component item with what
carries and what is lost, before anything changes. The values of the
parameters both items have (by key; formulas excepted) carry; the new
item's type is the one whose columns match them, else the type of the same
id, else the middle one; carried columns that differ from it are Custom.
The copy keeps its placement, host and record identity; a copy still named
after its old item or type takes the new type's name.

**The stretch-plane tool** (board B2): *Add stretch plane* on a parametric
copy with drawn geometry arms the Section Plane gesture on that copy. Click
a face: the plane takes the copy's axis nearest the face and starts on it,
across the copy, in its own violet; it slides along that axis with the
cursor; a second click places it, or type its distance in from the face.
What lies between the plane and the picked face moves; Tab moves the other
side, S makes it symmetric.
An axis that has a plane already gets it moved there (dragging a plane,
its parameter and saved size kept); another axis gets a new plane bound to
its size parameter (Width, Depth, Height), made if missing. The position is
filed in the master's frame (the copy's own stretch undone), every copy
follows in the same step, and a plane that would invert a type is refused.

## 2a. Hosting is a role

A component is hosted when it **declares** a hosted role, never because of
its class. `values.roles.host` names the host classes it sits in (`class`,
walls when it names none, as every older copy did) and its default sill
(`sill`, mm from the host face's lower edge). What a plan draws in its
opening is not the role's: it is the template's plan symbol part
(`plan_symbol`, docs/documentation.md §2), so a door's leaf and arc are data
of the openings add-on. A role that still names a `symbol` (older files)
is read once: its template gains the plan symbol part that draws the same
shape and the role forgets the word (`live/presets.rs` `migrate_symbols`). A copy carries it as `ext.host_role`
(`component_copy` writes it); a socket box in a wall, a vent in a roof, a
sleeve in a slab or a hanger on a beam are hosted the same way as a door.
The role can declare an `offset` in millimetres from the host face and bind
the opening to length parameters, for example
`"aperture": {"width": "clear_span", "height": "clear_height"}`.
Placement and resizing read the same parameters. Older imported families
retain their Opening Width/Height and Rough Width/Height mappings.

The member presets of a type table declare theirs as `values.host` (the
Door leaf example), so *Cut its opening in its host* hosts a member its
path crosses.

**Any element is a host.** The inspector's *Hosted in* is a class picker
over every class in the model (most used first, with its count) and the
IFC vocabulary (`core.ifc_tables`), searchable; several classes may be
ticked (a wall brings its standard case along); none is *Free*. One step,
every copy follows (`component.host` → `component_template_set`).

Placing a hosted copy picks a planar face of an element whose class the
role names: upright, sloped or level. The host frame's x runs along the
face, y through it and z "up" the face: world Z projected on the face, or,
on a level face (a slab's top), the host's own longest side. Openings are
cut in that frame (`hosted_openings.rs`), so a sleeve's hole goes through a
slab as a door's goes through a wall. A sill typed in the place tool
(`1.4;0`: sill ; offset) is measured up the face from its lower edge on an
upright, a sloped and a level face alike; on a level face it holds against
the cursor until another host is picked.

**What a copy does to its host is the hosted detail's**, never the
component's. The detail's contents item marked `hosted_opening` says it:

| Detail contents | Cuts | IFC |
|---|---|---|
| `{"key": "opening", "hosted_opening": true}` | an opening through the host | `IfcOpeningElement` `.OPENING.`, the copy `IfcRelFillsElement` |
| the same with `"depth": "<expression, mm>"` | a recess that deep, from the face the copy is on (`hosted.depth`, `host.thickness`, `hosted.width`, `hosted.height` and the detail's parameters); as deep as the host is an opening | `IfcOpeningElement` `.RECESS.` |
| no `hosted_opening` item | nothing: the copy is linked to its host and the host is never touched (a hanger on a beam, a bracket on a column, a fitting on a face) | no opening, no fill |

A fitting can extend past its host face. An opening or recess must fit
inside the face and clear the occupied depth of other cuts.

The **Hosted in** class picker includes the IFC subtypes of each selected
class. For example, selecting Plate accepts Plate Standard Case. Selecting
the subtype alone restricts the host to that branch of the schema.

A hosted detail's `values.rule.roles.host` has two class lists.
`may_be_chosen_on` controls the inspector's **Hosted detail** menu.
`default_on` controls automatic placement. Both include IFC subtypes.
`["*"]` matches any host and `[]` matches none. Earlier details with
only `class` use that list for both purposes. A matching fill-specific rule
has priority, followed by a generic rule naming the host class, then a
generic wildcard. Model details precede bundled details at the same rank.

The bundled opening is the default for walls, slabs, roofs, coverings and
plates. Other hosts default to a fitting that cuts nothing. A person can
choose an opening, a recess as deep as the copy, or a fitting on any of
these hosts. Changing the detail mends the old cut and applies the new
choice in one undoable step.

**A copy follows its host.** The hosted junction keeps the copy's pose in
the host's frame: the host moves or turns, the copy goes with it. A host
that is deleted leaves the copy where it is and its junction *lost* (role
`host`), never bound to another element; undo brings both back. The copy
moved by hand is re-linked where it lands (a cut is re-cut there, or
refused and put back when it would leave the face).

Imported families read their role from the collection’s editable category mappings (§3). The bundled defaults place Doors and Windows in walls, Electrical Fixtures in walls with a
300 mm sill. Older files whose copies were marked `library_host: "wall"`
read their sill from a small legacy table, for those files only.

## 2b. Drive from… (board B3)

Recipe parts inside a drawn component (a Sweep: a rail, a stile) follow the
parameters by **Drive from…** on any of their numbers: the length, the
turn, every number of the section (`profile.params.*`). The answer to
"recipe rows inside a master have no per-copy instance" is **values
evaluated per copy before the recipe runs**, with no table row per copy:

- The first time a number of a master's sweep is driven, the part is
  captured into the template as a recipe part, `contents[]`:
  `{key, name, replaces: <master child uid>, sweep: {profile, attachment,
  rotation, mirror, segments}, path: {points}, xform, fields: {"length":
  "W - 100", "profile.params.width": "D / 10"}}`. Its section drawn in a
  sketch travels with it. The master is never edited: the part it replaces
  is left out of the definitions built from it.
- When a definition is built for a value set (`build`), each field is
  evaluated with the copy's resolved parameters (the junction expression
  grammar, `live/expr.rs`), then the recipe runs (`sweep::generate`). Copies
  whose values are equal share that definition (`key`), so a recipe runs
  once per value set: rows instanced per definition, without rows.
- Stretch planes move plain geometry only; a driven part follows its own
  numbers (a rail re-lengths, it is not scaled).
- `component_parts(scene, placement)` lists a copy's recipe parts with
  their numbers for that copy and what drives each;
  `component_drive(history, placement, part, field, expr)` binds one (none
  returns it to the plain number it has for that copy). A value that breaks
  a part ("Rail: length -500 mm") is refused for every copy and nothing
  changes. The inspector's *Parts* section shows each number, *from W - 100*
  when driven, with Drive from…: one expression field, the parameters as
  chips and ready rules (*= Width*, *Width − 100* keeping today's
  difference).

## 3. Imported families (boards A, D, E)

Import reads the category mappings in `resources/components/import-defaults.json`.
An `import-defaults.json` in the folder being imported overrides the listed
fields for that collection. For example, the following mapping places a
fixture on a duct, 100 mm along the face and 25 mm from it. A family’s own
export class takes precedence. Set `role` to `null` for free placement.
Reimport the folder to apply edits to its library types.

```json
{"electrical fixture": {"role": {"hosts": ["IfcDuctSegment"], "sill": 100, "offset": 25}}}
```

Imported `.rfa` folders are a **source** of Components (Source › Imported
.rfa › the folder's name); the Families tab is gone and its entry points
(`open_library("families")`, Import collection…, now Import .rfa folder…)
open Components on that source. One item per family file; its types are a
type table whose columns are the family's parameters plus Geometry. The
honesty of each item and type is shown plainly and filterable (Geometry ›
Follows values, Parts swap per type, Same for every type, Box placeholder):

| Reader's `geometry_source` | Shown as |
|---|---|
| `nested_type` | Parts swap: another type swaps the nested parts for that type's saved ones |
| `saved_instance` | As saved: the file was saved at this type |
| `as_saved` | Same geometry: one mesh for every type; Width is data |
| `none` | Box placeholder: a catalog row with no geometry |

Pack and Library components show a thumbnail of their middle type, built
in a scratch scene (nothing reaches the model) and drawn as a placed
component's is.

Revit's parametric forms are not re-solved. Per-type geometry exists only
where the file has it (nested swaps) or where stretch planes are on.
**Stretch planes** on a family are opt-in (decision 3): Add stretch
planes… proposes Width through the middle (both sides) and Height a fifth
below the head, tries every type (a type smaller than what lies beyond a
plane is refused) and saves them beside the Library item
(`collection.json` › `stretch` › file stem); the `.rfa` is never rewritten.
Catalog-only types then get the stretched saved mesh instead of a box.
Values from an `.rfa` stay read-only data (decision 4: no Custom while
nothing follows them). Once the family has stretch planes, the parameters a
plane follows are editable per copy: the copy moves onto a definition
stretched to its Custom values (`ext.rfa_custom`, the record's `.rfa
parameters` saying the copy's size), in one step; Revert returns it to its
type's.

**Keys (decision 9).** New imports key a type `family:rel:<digest(path
inside the folder, type name)>`, so the same folder on another machine or
after a move gives the same keys. Older `family:<collection>:<digest>` keys
stay readable as type ids, verbatim. A placed type is found by its key,
else by the pair (file, type name).

**Migration (board E).** Manifests are read as they are; nothing is
rewritten on open. A model whose folder is missing swaps between the types
it carries (each is a definition in the model) and says so, with Find the
folder….

## 4. IFC (decision 6)

Every component type used is a registry type (`component:<template>:<type
id>`) and an IFC type object (IfcDoorType, IfcWindowType, IfcFurnitureType…
by class) with `IfcRelDefinesByType`. Mapped values go where the mapping
says: on the type object (`on: "type"`, a column by default) or on the
occurrence (a per-copy parameter by default), as a property of a named set
or as an entity attribute (an enumeration is written as `.VALUE.`). The
generic door pack maps its hand to `IfcDoorType.OperationType` and the
IFC4 occurrence's `OperationType`; nothing in the code knows doors.
Unmapped values of a copy are written in `Built_Parameters`.

## 5. Packs

`addons/doors-windows-generic` (CC0, decision 7): Door single leaf and
Window, drawn from their values (frame, leaf, handle by hand, mullions by
lights, glass), with their mappings to `Pset_DoorCommon`,
`Pset_WindowCommon`, `OperationType` and `PartitioningType`. The bundled
Door leaf (types-examples) stays as the Types example. Packs requiring
`component.v1` need this build.

## 6. Not yet

- Type-valued parameters (swap a nested component's type): later
  (decision 8); imported nested swaps keep working from the file.
- Drive from… on a Repeat's count or spacing, a cut's offset or an
  extrusion's depth inside a drawn component: §2b drives Sweep parts; the
  other recipes need the same capture (their sources travel with them).
  Box parts' `repeat.count` is an expression already.
