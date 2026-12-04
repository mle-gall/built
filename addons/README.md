# Trade add-ons

Trade content (standard steel sections, steel and timber connection
details, duct and pipe penetrations) is not part of the app bundle. Each
folder here is the source of one downloadable pack. The website will
host the built packs later. Until then, build them and install them with
Library › Profiles or Presets › Import pack…

All pack content is **CC0-1.0**.

## Layout

```
addons/<pack-id>/
  pack.json                 manifest, pack format 2 (docs/junctions.md §10, Portable detail packs)
  rows/<uid>.builtpreset    one preset row per file, named by its uid
  items/<kind>/<id>.json    optional Library items: schedules, set recipes, view templates, title blocks
```

- `<pack-id>` is the folder name and the file name of the built
  `<pack-id>.builtpack`. Use lowercase words and the region or standard
  last: `steel-profiles-en`, `steel-connections-aisc`.
- `pack.json` holds `format: "built.presets"`, `v: 2`, `rows` (the row
  files in display order) and `pack`: a fixed random 32-hex `id`, `name`,
  semantic `version`, `author`, `licence: "CC0-1.0"`, `description`,
  `units`, `requires` (`built` and the features the rows use) and `files`
  (each row file's `sha256:`).
- A row carries its own `uid` (16 hex, stable for its whole life), `rev`
  (raise it when the content changes, so installed copies are offered the
  update), `pack` (the pack's display name), `provenance` (`created_with`,
  and for catalogue data its `source` and `standard`), `depends` and its
  own `hash`.
- A profile size row (hand-written packs: timber, ducts) sets
  `profile_size: true` and stores the whole section in `values.profile`:
  `library` key (`basic/timber`), generic `family` (`i`, `channel`,
  `angle`, `rhs`, `chs`, `rectangle`...) with its `params` in mm, and
  `catalogue` (name and series). The family is a bundled parametric
  profile, so a placed member keeps its geometry without the pack.
- A profile item row sets `profile_item: true`: one Library item per
  series as the standard names it (HEA, IPE A, W, HSS rectangular), its
  sizes as a **type table** in `types` (the serde form of
  rust/built_types `Table`: `v`, `label`, `name`, `columns`, `rows`).
  `values.profile` is the default type (the middle row of the sorted
  table) as a member uses it: `library` (the type id), `family`, `params`,
  `catalogue.name` and `type`, the placed object's `TypeRef` (`item` uid,
  `id`, `name`, `item_name`, `label`, `values`, `drives`).
  `provenance.group` is the heading the Library lists the item under
  (`I and H`, `Channels`, `Angles`, `Tees`, `Hollow`, `Pipe`).
- A type table's **columns** are the pick keys first (`size`; AISC
  depth-weight shapes `depth` × `weight`; AISC Pipe `nps` × `schedule`),
  then the dimensions, each naming the family param it `drives` (`h` →
  `height`, `b` → `width`, `tw`/`t` → `web`, `tf` → `flange`, `r` →
  `radius`, `r2` → `toe` or `inner`, `slope`, `flange_at`; a round tube's
  `D` drives `height` and its copy `Dw` drives `width`), then the
  `computed` section values from the drawing (`A` cm², `mass` kg/m, and
  as `more` columns `Iy`, `Iz`, `Iu`, `Iv` for angles, `Wy`, `Wz`). A
  type's driven values give exactly the params the generator drew and
  checked. Listed area and mass stay in `source/report.md`.
- A table **row** is one type: `id` (stable for its whole life; for the
  steel packs the per-size row's old library key, `en/he200a`,
  `aisc/w8x18`, so older files map to item + type), `values` by column
  key, `aliases`, `source` (the source id of `source/sources.json`, with
  `;column=id` for single columns from another source) and `provisional`.
  The row stores no name: the table's `name` template (`{item}` and
  column keys in braces) or `{item} {key}` makes it ("HEA 200",
  "W12 × 26", "Pipe 2 · STD").
- **Aliases** are other names a type is searched by: the old designation
  ("HE 200 A" for HEA 200), spellings without spaces ("HEA200",
  "HE200A"), German names (IPBl, IPB, IPBv for HEA, HEB, HEM), the
  designation as the standard body writes it (W8X18, ISMB 300 → MB 300)
  and for pipe the DN with the schedule its weight class equals
  ("DN50 Sch 40" for NPS 2 STD).
- A pack's table is read-only. A user's own types for a pack item (Save as
  type…, a CSV import) are kept at their Library destination (`model`,
  `project`, `mine`), beside the pack rows and marked by their `origin`;
  updating the pack replaces its rows and never touches them.
- Member presets in a profile pack (Steel column, Steel rafter) keep
  `library`, `family`, `params` and `catalogue` and add the `type` they
  use; their `depends` profile key is the type id. They never fix a
  member's role: no class lock and no node; the record's class is a default
  the role rule (direction or assembly) replaces.
- A component row (`primitive: "component"`, docs/components.md) is a
  parametric component: `values.params` (the junction parameter format
  with a `kind`: `length`, `count`, `number`, `choice`, `material`,
  `text`), `values.contents` (parts sized from parameters, `when` to show
  them), optional `values.roles.host` (placed into another object),
  `values.ifc.map` (which parameter goes to which Pset property or entity
  attribute, on the type or the occurrence) and a type table in `types`
  whose columns set parameters. The pack requires `component.v1`. It is
  listed in Library › Components with its types.
- A component may carry **plan symbols**: `plan_symbol` parts in
  `values.contents` (docs/documentation.md §2), a Fine and a Coarse 2D
  drawing (lines, arcs, polylines over its parameters) that a plan draws
  instead of the parts listed in `hides`. A door's leaf and arc or a
  window's glass lines are such parts, never app code. The pack requires
  `template.plan_symbol.v1` (`--rehash` names it).
- A detail that uses another row (a plate, a bolt) ships that row in the
  same pack. Several packs may carry the same row: same uid, same content.
- **Library items** (docs/documentation.md §1.8) sit beside the rows:
  `items/<kind>/<id>.json` holds one Library item (`format:
  "built.library"`, `v: 1`, `kind`, `id`, `rev`, `name`, `data`) of kind
  `schedules` (`built.schedule`: what it lists, its columns by field),
  `recipes` (`built.set_recipe`), `scenes` (`built.view_template`) or
  `title_blocks` (`built.title_block`). The manifest lists them as
  `items: [{"kind", "file"}]`, each file hashed in `files` like a row, and
  `requires.features` names `items.v1`. A pack may hold items only. An
  item names a class or a parameter key, never a pack, so an openings pack
  ships its door and window schedules and a steel pack its member list.
  Import pack… checks every file first and keeps rows and items at the
  chosen destination together: all or none.

## Generated profile packs

The `steel-profiles-*` packs are generated. Their `source/` folder holds
one CSV per family with only the published defining dimensions
(`designation, h, b, tw, tf, r1, r2, slope, mass, area, status, source`;
mm, %, kg/m, cm²), `sources.json` (where each value came from, how the
family is drawn), the converter's `crosscheck.md` and the generator's
`report.md`. `scripts/build_steel_profiles.py` draws every size with the
parametric families, computes area, mass (7850 kg/m³), second moments and
elastic moduli, keeps a size only when its area and mass match the listed
values within 1 % (2 % for sloped flanges), and writes **one row per
series item** (a family CSV's `series`, HE split by suffix into HEA, HEAA,
HEB, HEC, HEM and HE heavy, IPE by variant into IPE, IPE A, IPE AA, IPE O,
IPE V) with its sizes as types, and `pack.json`. An item's uid is
`sha256("built/steel-profiles/item/<prefix>/<series slug>")[:16]`; its
`rev` rises when its content changes. Per-size row files left from an
older build are removed; the pack's other rows (member presets) are kept.
`source/report.md` lists the items, and for AISC the DN aliases to
confirm. `addons/steel-profiles-PROVENANCE.md` sums up the sources; every
type is `provisional` until checked against the purchased standard.

```
.venv/bin/python scripts/build_steel_profiles.py            # all steel profile packs
.venv/bin/python scripts/build_steel_profiles.py --check    # what would change
```

## Commands

```
python3 scripts/build_addons.py --rehash      # after adding or editing rows
python3 scripts/build_addons.py               # all packs into dist/addons/
python3 scripts/build_addons.py --dist DIR steel-profiles-en
```

`--rehash` needs the built_core module, so run it with the repo's venv. It
lists new `rows/*.builtpreset` and `items/<kind>/*.json` files in the
manifest and updates the row and file hashes. It rewrites only the files whose content changed. A build
refuses a folder whose files do not match their hashes. Archives are
deterministic: the same sources give the same bytes.

`packaging/` never copies this folder into the app (packaging/native.spec
and packaging/native_check.py refuse it). Tests install packs from here
through `tests/addon_cases.py` into a temporary library; see
tests/test_addons_build.py and tests/test_junction_library.py.
