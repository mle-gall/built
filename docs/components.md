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
object) is an optional role, `values.roles.host`, never a door feature.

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
expression is true when not zero, which is how junction contents switch on
a parameter.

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

A hosted copy's opening follows its new size in the same step (the link's
outline is re-read and the wall re-cut, as `refresh_hosted` does for typed
members).

## 3. Imported families (boards A, D, E)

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

Revit's parametric forms are not re-solved. Per-type geometry exists only
where the file has it (nested swaps) or where stretch planes are on.
**Stretch planes** on a family are opt-in (decision 3): Add stretch
planes… proposes Width through the middle (both sides) and Height a fifth
below the head, tries every type (a type smaller than what lies beyond a
plane is refused) and saves them beside the Library item
(`collection.json` › `stretch` › file stem); the `.rfa` is never rewritten.
Catalog-only types then get the stretched saved mesh instead of a box.
Values from an `.rfa` stay read-only data (decision 4: no Custom while
nothing follows them).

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

## 6. Not in this lane

- Type-valued parameters (swap a nested component's type): later
  (decision 8); imported nested swaps keep working from the file.
- Drive from… on the numeric fields of recipe parts inside a drawn
  component (a Sweep's length, a Repeat's count): parts sized from
  parameters are written in the template's `contents` today.
- The stretch plane tool in the viewport (drag a plane, Tab: which side
  moves): planes are proposed by Make parametric… and Add stretch planes….
- Swap component… (another item, values carried by key).
