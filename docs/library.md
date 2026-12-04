# Library destinations and layout

Everything saved to the Library goes to one of four **destinations**, chosen
in the same Save to Library drawer for every kind:

| Destination | Where | Who sees it |
|---|---|---|
| **This model** | Inside the open file (its plugin data `library`, written through History) | Anyone who opens the file; it travels with it |
| **This project** | `Library/` beside the project's `.builtproject` | Every model of the project |
| **My library** | A folder on this machine for this user (below) | You, in every model |
| **Shared libraries** | Folders added in Settings › Library, each with a name and a read-only flag | Everyone who adds the same folder |

Built's own bundled content (RAL colours, starter components, parametric
profile families, built-in styles) is a fifth *source* in the browser, never a
destination, and is read-only.

The code: `rust/built_render/src/library_store.rs` (the folders, plain Rust,
unit-tested), `rust/built_render/src/library_host/destinations.rs` (the
preferences, the model's entries, the drawer, the browser rows and verbs)
and `rust/built_render/src/library_host/views.rs` (view templates and
title blocks).

## Kinds

| Kind | Saved from | Payload (`data`) | Use |
|---|---|---|---|
| `materials` | Library › a model material › Save to Library… | The material's dictionary; its image is carried in `<id>.files/` | Paint with it |
| `components` | Library › Components › a definition › Save to Library… | `{"file": "component.built"}`, the definition saved as a `.built` of its own in `<id>.files/` | Place a copy |
| `profiles` | Sketch workspace › Save to Library… (any drawing) | The `built.profile` file; its `use` (`profile` or `section`) says which tool it was drawn for and shows as *Use in · Sweep* or *Cut* | Use in Sweep (every closed drawing); Edit profile |
| `presets` | A live member › Save as preset | The preset row (`uid` is the item's id) | Use in Sweep or Cut |
| `styles` | Display panel › Save style… | The style's dictionary | Use this style (also listed in the Display panel's Style choice) |
| `scenes` (View templates) | View ▸ Scenes ▸ Save View as Template…, or Library › View templates › Save view as template… | `{"format": "built.view_template", "v": 1, "camera", "style", "hidden_tags", "hidden_folders", "section"}` (below) | Apply to this view |
| `types` | Save as type… on a member whose type was edited | `{"item": "<item uid>", "rows": [type rows], "hidden": [type ids]}`: types added beside an item's own rows, and the types hidden in pickers (docs/general-base.md, Types) | Listed inside the item, marked with where they live |
| `title_blocks` | On a sheet: right-click the title block › Save to Library…, or Library › Title blocks › Save title block… | `{"format": "built.title_block", "v": 1, "fields": {…}}`: the title block's rows, columns, layout, lines and colours, never its place on the sheet | Use on this sheet |
| `schedules` | Library › Schedules › New schedule…, or an add-on pack's items | `{"format": "built.schedule", "v": 1, "lists", "rows", "columns", "group", "scope", "footer"}` (docs/documentation.md §4): what it lists, one row per copy or per type, its columns by field | The detail shows its table for this model, cells editable; Copy to… › This model keeps it in the model |
| `recipes` (Set recipes) | An add-on pack's items | `{"format": "built.set_recipe", "v": 1, "paper", "rules", "revision_scheme"}` (docs/documentation.md §1.3) | Copy to… › This model keeps it; Generate set reads it (slice G1) |

A drawn sketch is saved as a profile, whatever tool it is for. Sections
were a kind of their own until 2026-11-30 (docs/audit/library.md, L1):
a `sections/` folder and a model's `library.sections` entries are still
read as profiles with their ids and revisions, a save of one writes it to
`profiles/` and removes the old copy, and the first listing of a writable
folder moves the whole `sections/` folder into `profiles/` (the newer
revision wins). Browser keys and recents that say `saved:sections:…`
resolve. A drawing for Cut groups as *For Cut* when it has no tag.

**View templates.** A view template is a view's setup without its place:

| Part | Saved | Applied |
|---|---|---|
| `camera` | `perspective`, `two_point`, `fov_deg`, `lens` | The camera's kind and lens; where it stands and looks stays |
| `style` | The display style's dictionary | Becomes the active style |
| `hidden_tags`, `hidden_folders` | Each hidden tag as `{"key", "name"}`, hidden tag folders | Tags are matched by key, then by name; the others are shown. Tags of the template that this model lacks are counted in the toast |
| `section` | The active plane's dictionary (name, point, normal, fill), `planes_shown`, `cuts_shown` | The model's plane with that id or name becomes active; a model without it gets the plane (one History step) |

Applying is not a History step (as recalling a scene is not), except for a
section plane it has to add. Add Scene afterwards keeps the result as a
scene of the model.

**Title blocks.** Use on this sheet writes the fields onto the title block
of the sheet in front in one History step and keeps it docked in its
corner whatever its new size; a sheet without a title block gets one. With
no sheet in front the Library says so.

**Schedules.** The detail of a schedule shows its table for the model in
front: one row per copy (or per type, with a count), grouped, sorted and
totalled. A cell reads as where an edit of it goes: a copy's own value in
ink, a type value in blue (editing it asks *Change the type · n copies* or
*This copy only*), a formula, a worked-out value or a linked element's
value in grey, with the reason on hover. Double-click edits a cell as one
History step through the inspector's own command; what cannot be edited
says why. *Rows*, *Linked files* (listed by default, read-only, with a
*Source* column that can be hidden) and *Edit…* change the schedule item
itself. Add-on packs ship schedules and set recipes as items
(addons/README.md).

Junction details are presets too. Import pack… (Presets) reads a pack
folder, a `pack.json` or a `.builtpack`. It checks every file's hash and
stores the pack's rows at the destination you pick, every row or none.
Share pack… writes a pack of a detail, or of its whole pack, with the
presets and components it needs. See docs/junctions.md, Library and packs
(J6).

Two kinds keep "This model" in the model's own tables instead of the
`library` entries: a component's This model is its definition kept when
unused (Keep when unused), and a preset's is the model's preset table, so
the Sweep and Cut pickers keep reading them where they always did.

## My library's folder

| Platform | Default |
|---|---|
| macOS | `~/Library/Application Support/Built/Library` |
| Windows | `%APPDATA%\Built\Library` |
| Linux | `$XDG_DATA_HOME/built/library` (`~/.local/share/built/library`) |

With a settings profile (`--settings`, `BUILT_SETTINGS_DIR`, every test) it
is `<profile>/data/Built/Library`, so tests never touch the real folder.
Settings › Library changes it (for example to a synced folder) and adds,
edits or removes shared libraries. The preferences keys:

| Key | Value |
|---|---|
| `library/root` | My library's folder, empty for the default |
| `library/shared` | JSON list of `{"name", "path", "read_only"}` |
| `library/last_destination` | JSON `{kind: destination key}`: the drawer's default next time |

## The folder layout

Every folder destination has the same layout:

```
<root>/
  .migrated-v1                 the one-time migration ran (its log)
  materials/
    9f1c2d3e4b5a6978.json      one item
    9f1c2d3e4b5a6978.png       its thumbnail (optional)
    9f1c2d3e4b5a6978.files/    the files it carries (optional)
      oak.png
  components/
  profiles/                    drawings for Sweep and for Cut, catalogue items
  presets/
  styles/
  scenes/
  title_blocks/
  schedules/
  recipes/
```

One item, `<kind>/<id>.json`, UTF-8 JSON written atomically (temporary file
renamed over it):

```json
{
  "format": "built.library",
  "v": 1,
  "kind": "materials",
  "id": "9f1c2d3e4b5a6978",
  "rev": 2,
  "name": "Oak",
  "description": "Oiled, for the stairs",
  "tags": ["Wood", "Interior"],
  "saved": 1795000000,
  "data": {"name": "Oak", "color": [0.6, 0.4, 0.2], "texture": {"path": "oak.png"}}
}
```

| Field | Rule |
|---|---|
| `id` | 1–64 characters of `[0-9a-z_-]`; the file's name. The same item keeps its id in every destination. |
| `rev` | Starts at 1; every save of the same id raises it by one. |
| `data` | The kind's payload. Paths inside it are relative to `<id>.files/`. |

**Identity.** A re-save of the same thing keeps its id: a material by its
name, a style by its name, a component by its definition, a preset by its
`uid`, a profile by its name (as the older folder did) or by the item it was
opened from. Copy and Move keep the id and revision, so a copy is
recognised wherever it is.

**Revisions.** When the same id is in several destinations, the browser
offers **Update to the newer revision** on every writable copy older than the
newest one. A Copy onto a newer revision is refused ("The destination has a
newer revision"); a Move replaces it.

**Read-only.** A shared library marked read-only is listed but never offered
as a save target, and its items have no Move, Edit or Delete. A save to it
from a script fails with "<name> is read-only". A folder that cannot be
written is reported when saving.

## Migration

The first time My library is used, the items saved before this layout are
copied in, once per folder (`.migrated-v1` records it):

| From | To |
|---|---|
| `<data>/Built/profiles/*.builtprofile` | `profiles/` (the `use` stays in the data); id from the file name |
| `<data>/Built/presets/*.builtpreset` | `presets/`; id from `uid`, revision kept |
| Preferences `library/mine` (My library's materials) | `materials/`; id from the name, category as a tag |
| Preferences `styles/user` (saved styles) | `styles/`; id from the name |

Nothing is removed: the old files and preferences stay, and an old item stays
listed until its copy is in My library. From then on the copy is the one the
browser edits and deletes. `sketch_workspace.save_profile` still writes the
older profiles folder for scripts.

## The browser

Every row and tile shows where its item lives (a chip on the tile, a word on
the row). The side list's sources are In this model, Recently used, This
project, My library, each shared library and Bundled; This project and a
shared library appear when they hold something of the open type. The
Components tab has the same sources as Source facets. A saved item's menu and
details offer Use, Edit name and tags…, Copy to…, Move to…, Update, Reveal in
Finder (folder destinations) and Delete… (writable ones).

**Thumbnails of drawings.** A drawn profile's tile shows the drawing itself: outline, closed regions filled. It is rendered from
the sketch (`sketch_thumbs.rs`), under a key made from the drawing's
curves, so the same drawing is rendered once and reused, in every
destination and in the model, and an edited drawing is rendered again the
next time the tab lists it. No picture file is stored for it. A title
block's tile is drawn the same way from its size, rows and columns, and a
view template's is a box as its camera kind shows one (parallel,
perspective, two-point), cut across when the template cuts the model.

**The header in a small window.** The right group (menus, search, close)
is laid out first and the left group takes what it leaves. Room goes, in
this order, to the tabs at their usual spacing, the title, then the search
beyond its least width; when it runs short the title goes first, then the
tabs draw closer together (other tabs' counts already hidden). The search
shortcut is shown only where it does not print over the placeholder. At
1280 × 800 the eight tabs, the type's button and both menus fit. Narrower
still (1000 wide), the title and the usual spacing stay and the tabs that
do not fit fold into a More menu after the ones that do; the current tab
always shows.

## Types

Library › Profiles lists one item per series (HEA, IPE, W, UB…), grouped
by pack and by the pack's shape families (I and H, Channels, Angles,
Hollow, Pipe), with its type count and depth range. The detail holds the
item's type list: a filter per pick key (chips from the key's own values,
and one field that takes a value, a range `200–300`, a bound `≥ 240`, or
a name or alias), the last used type preselected (blue dot), Place
<type> as the one primary (Enter or double-click; it arms Sweep with the
type), Duplicate to edit, Export CSV…, Hide types in pickers…. Search
ignores spaces, case and ×, and reads aliases: "hea200", "HE 200 A",
"IPBl 200" and "W8X18" land on the type row.

**Pack tables are read-only.** Duplicate to edit makes a My library item
"HEA (copy)" that keeps the rows' ids. A single type saved with Save as
type… is an *addition*: a `types` entry at the chosen destination, listed
inside the item with its source, never merged into the pack, so a pack
update cannot overwrite it. Hide types in pickers… is also kept in that
entry (per destination); placed members keep the type.

**The table editor** (Edit table on a writable item): Row, Duplicate,
Column, Import CSV…, Export CSV…, Done; a header opens the column's key,
label, kind, unit, pick key and what it drives; every problem is named in
one bar. CSV headers are `key##kind##unit` (key first); known headers map
by key or label, computed columns are ignored, unknown ones become new
columns, and every bad row is named ("row 5: h “36O” is not a length",
"“GL30x” is not a Grade (GL24h, GL28h, GL32h)", "140 × 360 already
exists (row 4)"). Rows with problems are skipped; nothing is written when
none is ready. Presets no longer list pack sizes.

## Trade add-ons

Build the portable archives with `python3 scripts/build_addons.py`. Each
source folder under `addons/` produces one format-2 archive in
`dist/addons/`. Import pack… in Profiles or Presets verifies the content
hashes and installs the rows together in the chosen destination. Pack
content is CC0-1.0. The website will host these packs later. The folder
layout, row rules and `--rehash` for authors are in addons/README.md.

New members store their section dimensions in the model. For older models
that saved only a catalogue key, import the matching profile pack into My
library before opening the model. Built then restores the dimensions, keeps
any overrides, and includes the recovered section on the next save.

| Resource | Where it lives and why |
|---|---|
| Steel profiles · EN, · AISC, · AS/NZS, · BR, · IS | Provisional add-ons generated from sourced dimension tables (`source/` in each pack, see addons/steel-profiles-PROVENANCE.md): every size with its family, dimensions, computed section properties and source, plus the steel sweep presets. Each size carries its family and dimensions into the model. |
| Steel connections · EN and · AISC | Add-ons containing plates, fastener and weld details and steel-specific cuts. The EN pack includes the original M16 group, an S355 plate and a Chequer plate deck (an 8 mm extrusion: two corners or a face, F puts it on top). The connection packs carry the plates their details use so plate schedules retain the material and mass. |
| Purlin connections · EN | Add-on containing the cleat and the bolt detail it uses. |
| MEP penetrations | Add-on containing Duct, Pipe and their wall and slab penetrations. |
| Timber joints | Add-on containing timber section presets and four framing joints. |
| Generic profile families | Bundled editable section geometry including I, C, L, T, Z, rectangle, round bar, round tube and rectangular tube. |
| Generic and Architecture presets | Bundled general fittings, a plate with user-chosen material, wall, opening, lining, frame, lintel, sill, corner and slab tools. |
| Metric and inch fastener tables | Bundled dimensions for the user-sized bolt primitive and for evaluating embedded fastener details after a pack is removed. |
| Colours, textures, styles, entourage and other starter components | Bundled appearance and scene resources. |
