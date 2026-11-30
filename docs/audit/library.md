# Generality audit: Library, data and vocabulary

Against `origin/main` at `9a25cf020` (2026-11-29). Area: Library kinds
and tabs, destinations, packs and add-on formats, the starter profiles,
Types tables, inspector and right-click wording, naming across the app,
filing and IFC defaults keyed on names. Tools, preset behaviour, roles,
junction detection and the beat scripts belong to the modelling lane
(refactor/audit-modelling); what this audit found there is listed at the
end, not changed here.

The test for each row (docs/general-base.md): is this a special case of a
missing general concept? Each row names the concept, at least two other
uses that need it, and the smallest general change.

## Owner question: Profiles and Sections, not the same thing?

**They are the same thing.** Both are a `.builtprofile` 2D drawing made
in the Sketch workspace (`built_draft2d::Sketch`), saved by the same
Save to Library… with the same payload, split into two Library kinds
only by the drawing's `use` field. What differs is which tool takes the
drawing: Sweep runs it along a path, Cut pushes it through a target.
That is a property of the drawing, not a different kind of thing, and
the split already costs:

- a saved section is a dead end. Library › Sections offers only *Edit
  drawing*: Cut never reads the Library (it takes presets, or a section
  drawn there and then with D), and Sweep does not list it although any
  closed drawing sweeps;
- two tabs, two empty states, two header actions (New profile…, New
  section…), two folders in every destination (`profiles/`,
  `sections/`), two branches in the store, the migration, the drawer and
  the browser;
- "Section" names three other things already: View ▸ Sections (section
  planes and cuts), a steel cross-section ("I and H sections"), and the
  translations make it worse (fr *Coupes*, de *Schnitte*: the words for
  a section view).

**Decision implemented:** one Library kind and tab, **Profiles**. A
modeller calls a 2D shape that a tool runs along or pushes through a
profile (sweep profile, cutting profile, profile families); it is
already the Sweep tool's word and the 64 steel series live there.
"Section" stays the word for section planes and cuts. A drawing's use
becomes a property shown as *Use in · Sweep* or *Use in · Cut* (the
Sketch workspace's switch, the item's details and a "For Cut" group in
the side list), not a kind. Every saved section is migrated (below);
every drawing, whatever its use, can be used in Sweep from the Library.

Migration: the store reads a retired kind's folder and model entries as
the new kind (`sections/` and the model's `library.sections` are read as
profiles, ids and revisions kept), writes go to `profiles/`, and a save
of a migrated item removes its old copy. My library's `sections/` folder
is moved into `profiles/` once (item by item, the newer revision wins).
Read-only shared folders are only read. Old `use: section` loose files
in the pre-library folder are listed and migrated as profiles. Browser
keys and recents that still say `saved:sections:…` resolve.

## Findings

Ordered by impact. Size: S under a day, M a few days, L a lane.

| # | Where | What it special-cases | The concept | Who else needs it | Proposed change | Size | Owner decision |
|---|---|---|---|---|---|---|---|
| L1 | `library_store.rs` KINDS, `library_host.rs` `SectionsProvider`, `library_view.rs` TYPES, `destinations.rs`, `sketch_workspace.rs`, `ui/sketch.rs` | A drawing for Cut as its own Library kind and tab | One 2D shape kind, use as a property | Sweep, Cut, Extrude (Slab outline), Opening and Penetration cutters, gutters, mouldings | One kind and tab **Profiles**, `use` as *Use in* and a group; migrate saved sections (above) | L | No (default plan) |
| L2 | `destinations.rs` `apply`, `library_view.rs` detail | A saved section has no *Use*; Cut never reads the Library | A Library profile usable by any tool that takes a shape | Cut (notch, slot, opening), Sweep, Extrude | Library side done with L1 (every drawing *Use in Sweep*). Cut taking a Library profile on the picked face is for the modelling lane (M1) | S here | No |
| L3 | `library_view.rs` `verbs_of`, `saved_detail`, `verbs.rs` | *Edit drawing*, *Open the drawing* and *Edit profile* for one verb (open a 2D shape in the Sketch workspace) | One word per verb | Library items, members' right-click, the Sketch breadcrumb | **Edit profile** everywhere | S | No |
| L4 | `structure.rs` `file_sweep` | A preset's `node` (a display name: "Slabs", "Ducts") is used as the node *key*: a model whose Slabs node has another key (any template, a node renamed or made by hand) gets a second "Slabs" | Filing by key, names are labels | Every preset with a node (Wall, Slab, Footings, Duct, Joist, Plate), junction parts | Resolve the preset's node by key, then by name (case and spacing ignored), then by the node whose recipe gives the element's class; create one only when none matches | S | No |
| L5 | `library_host.rs` `FamiliesProvider::run`, `library_view.rs` detail | Imported family types: door and window by category *name* (`"door" \| "doors"`), their hosting detail by two hard-coded preset uids, *Place door* / *Place window* by name | A category maps to a record class; a hosted class finds its detail by the details' own rules (`meeting: hosted`, `roles.hosted.class`) | Doors, windows, skylights (IfcWindow), access hatches, MEP penetrations, any hosted family a pack adds | Category → class from a table (data), the detail from the first hosted detail whose rule takes that class; the button says *Place <type name>* | S | No |
| L6 | `library_view.rs` `group_rows` | Group order hard-coded as a steel table reads it (`I and H, Channels, Angles, Tees, Hollow, Pipe`) | A pack orders its own groups | Timber (sawn, glulam, LVL), ducts (rectangular, round, oval), pipes, cable trays | Order groups as the pack lists its rows; unknown packs alphabetical | S | No |
| L7 | `chrome_actions.rs` Sweep picker rows | Every profile row reads *IfcBeam* (*IfcWall* for `basic/wall`): the class keyed on a profile key and stale since member roles | A profile says nothing about use; the role comes from the rule | Every profile, every pack | The row's right column shows the shape family (I and H sections, Round tubes…), never a class | S | No |
| L8 | `ui/command_palette.rs` preset rows | Swatch colour from the material *name*: `C24`, `C16`, `Timber`, `Concrete`, `Aluminium`, `Stainless steel` | A material's own colour | Any material a pack names (S355, Galvanised steel, GL24h, Brick) | The model's material of that name, else the finish class of the name (`material_finish.rs`, the classifier the renderer already uses) | S | No |
| L9 | `resources/profiles/starter.builtprofile` | Use-named sizes listed as shapes: *Wall 200 × 2700* (a rectangle), *Round rail* (a round tube), *Channel 100 × 75* (the Gutter's), *Rebated trim* (the Moulding's) beside the plain Rectangle, Round tube, C and L sections | A profile is a shape; a use is a preset | Wall, Handrail, Gutter, Moulding presets; any pack preset with its own size | Profiles lists shapes; the use-named sizes stay as their presets' sizes, hidden from Profiles and the picker, keys kept for files | S | No |
| L10 | `addons/timber-joints`, `addons/mep-penetrations` | Per-size pack rows (`profile_size: true`: Timber stud 45 × 95, Timber joist 45 × 145, Duct 400 × 200) beside the per-series items with type tables the steel packs use; the Profiles tab keeps a separate code path for them | One profile item per series with its sizes as types | Timber, ducts, cable trays, gutters, glazing bars | Timber and duct series as `profile_item` rows with type tables; the member presets reference a type, as the steel member presets do; old per-size rows still read | M | No |
| L11 | `resources/presets/packs/types-examples.builtpreset` | The bundled "generic" Rectangular section carries timber grades (C16, C24, GL24h, GL28h) and North American timber aliases (2x4, 2x6) | Trade content in add-ons | Timber pack (L10) | Grades and timber aliases move to the timber pack's series; the bundled example keeps b × h and a neutral text column | S | No |
| L12 | Library tabs *Components* and *Families* | Placeable definitions in two tabs: Families are components imported from a collection folder whose types come from the file | Components with a type table (Types already allow it on any item) | .rfa families, a pack's door sets, furniture with sizes | One Components tab; an imported collection becomes a source, its family types the component's types | L | **Yes**: may imported family collections become Components with types, and the Families tab go? (layout change, for a board) |
| L13 | `addons/steel-profiles-*` (Steel column, Steel rafter, Steel member, Wide flange beam), `timber-joints` (Timber joist, Timber stud) | Presets that fix a role's class (IfcColumn, IfcBeam JOIST…) while member roles now come from direction by rule (2026-11-29) | Role from the rule; a preset carries material, attachment, record defaults | Every member preset of every pack | Keep one member preset per material and section series without a fixed class; Column, Beam, Joist come from the role rule | M | **Yes**: drop the fixed-class role presets from the packs? Junction details name roles "Column" and "Rafter"; the garage beats may use them |
| L14 | `start_view.rs` `STEEL_PRESETS`, `STEEL_ROLES` | The Steel fabrication template's presets and role rule are Rust string constants | Templates as data files | Every template (Steel, Timber frame, MEP, Survey) | Templates read from `resources/templates/*.json` (nodes, roles, presets) | M | No, but the Column preset in it is the modelling lane's (M5): do after it |
| L15 | Library kind `scenes` | Label *View templates*, menu *Save View as Template…*, header *Save current view…*, id `scenes` | One name per concept | — | Header *Save view as template…*; the id stays (file format) | S | No |
| L16 | `inspector/records.rs` junction card, `library_view.rs` model component | *Edit inside* (a junction), *Open definition* (a model component) for *Open for editing* (groups, components) | One word per verb | Groups, components, junctions, Repeat copies | **Open for editing** everywhere | S | No |
| L17 | `inspector/records.rs` Repeat card, `verbs.rs` links | *Edit source* means two things: a Repeat's source copy and a linked file's source file | One word per concept | Repeat, Linked files | Repeat: *Edit the original* | S | **Yes**: general-base §5.4 names the Repeat verb *Edit source* (an approved board); rename it? |

## For the modelling lane

Found while auditing; tools, preset behaviour, roles, junction detection
and beats are that lane's, so nothing here was changed.

| # | Where | What it special-cases | The concept | Proposed change | Size |
|---|---|---|---|---|---|
| M1 | `tools/cut.rs` (L and D) | Cut takes presets or a section drawn on the spot; never a Library profile | Any tool that takes a shape takes a Library profile | Cut › L lists Library profiles (those with *Use in · Cut* first); picking one places it on the picked face as D does, seeded with the drawing; the Library then offers *Use in Cut* | M |
| M2 | `live/meetings.rs`, `live/roles.rs`, `live/along.rs`, `live/junction/{walls,hosting}.rs`, `live/mod.rs` create_sweeps, `tools/sweep.rs` | A wall is recognised by its profile key `basic/wall` (meetings, wall junctions, hosting, along-walls, roles skip, default class, attachment, `wall_junctions`) | Element identity from its record class (IfcWall…) or a preset flag | Read the record class (the meeting index already has `WALL_CLASSES`); the profile key only as the older files' fallback | M |
| M3 | `live/junction/hosting.rs` | A fill without an explicit detail falls back to one hard-coded uid (`8ccdd727386a50c6`) | Hosted detail found by its rule | The first hosted detail whose rule takes the fill's class, then the generic one (the Library does this for families since L5) | S |
| M4 | `live/mod.rs` `cut_shortcut` | C, M, P and B are four hard-coded preset uids | A preset's shortcut is data (`values.key`) | Presets carry their key; the tool reads it | S |
| M5 | `start_view.rs` Column preset, `tools/sweep.rs` `direction: vertical` | Upright placement as a steel template's Column preset | A placement mode any Sweep preset can use (posts, piles, hangers, studs) | As the brief says: a mode of Sweep, the template's preset only a default | M |
| M6 | `tools/sweep.rs` `preset()`, `chip()` | Chip nouns keyed on library keys: *Wall* (`basic/wall`), *Timber member* (`basic/timber`), *Member* (the rest), *Drawn member*; a profile-less preset reads *Member · I section* | The chip names the preset, then the profile; the role word comes from the rule | Chip = preset name (if any) · profile name · attachment · rotation; no invented nouns | S |
| M7 | `addons/steel-connections-en` Chequer plate | A deck as an 8 mm extrusion preset | A plate or deck placed over members (sized from the members it covers, like `fit`) | A placement over a selection of members, any plate preset (grating, deck, plywood sheathing) | M |
| M8 | `tools/cut.rs` hints | "Pick the cutting section" | Profiles (L1) | "Pick the cutting profile" | S |

## Status (phase 2, refactor/audit-library)

| # | Status | Where it landed |
|---|---|---|
| L1 | **Done** | `library_store.rs` (`RETIRED`, `canonical`, `folders`, `retire_kinds`; list, read, copy, remove read the old folder), `library_host/destinations.rs` (model entries of both keys, `model_put`, `retire_once`, old browser keys), `library_host.rs` (Profiles lists every drawing; `SectionsProvider` and the tab removed), `library_view.rs`, `sketch_workspace.rs` and `ui/sketch.rs` (*Use in · Sweep \| Cut*, *Saves to Library › Profiles*, *New profile*), Draw › *New Profile for Cut…*. A drawing used in Sweep from the Library is captured as a sweep profile (`sweep_drawing`), so a drawing for Cut never becomes a second cutter in the model |
| L2 | Library side done with L1; Cut side is M1 | — |
| L3 | **Done** | *Edit profile* in the verbs, the details and the empty-state primary |
| L4 | **Done** | `structure.rs` `node_named` (key, then name ignoring case and spacing). Matching by class was left out: it would file a new wall under an *Existing* node of the same class |
| L5 | **Done** | `library_collections.rs` `family_class` (the type's *Export to IFC As*, else a category table) and `is_filling`; `library_host.rs` `hosted_detail_in` (the detail whose rule takes the class, else the generic hosted one); *Place in a wall* from the item's Host row |
| L6 | **Not changed** | The list names shape groups, not a trade, and an installed pack's row order is not kept (the store lists by name), so "the pack's own order" has nothing to read yet. Groups outside the list sort alphabetically. Revisit with a `group_order` in the pack format |
| L7 | **Done** | `chrome_actions.rs`: profile rows read family and source; preset rows read the profile's type, catalogue or size name (no `basic/…` keys) |
| L8 | **Done** | The host sends the rows' material colours (this model's material, else Built's of that name: `ui_set_material_colours`); the three name-keyed tokens are gone |
| L9 | **Done** | `starter.builtprofile` sizes carry `listed: false` and the preset they belong to; Profiles and the picker list 12 shapes |
| L10 | **Not done** | Converting Timber joist, Timber stud and Duct to type-table items changes how junction rules match those members (a typed member fits by its ticked types) and the garage beat 04 places Timber joist: needs the modelling lane's matching checked first. Old rows keep working |
| L11 | **Done** | The bundled Rectangular section has a *Finish* choice (Raw, Painted, Coated) and size-only aliases; no timber grades |
| L12, L13, L17 | Owner decision | Questions above |
| L14 | Waits on M5 | — |
| L15 | **Done** | *Save view as template…* |
| L16 | **Done** | *Open for editing* for a model component (Library) and a junction (record) |

Hands-on frames: `frames-audit-library/` in the worktree (lived-in profile:
nine recents, three missing; an older My library with a `sections/` item
and an older loose drawing for Cut). Steps: Library › Profiles (12 bundled
shapes, no Wall/Rail/Gutter/Moulding sizes), My library › *For Cut* (both
migrated, *Use in · Cut*, *Use in Sweep*), Enter arms Sweep, two clicks
place a member (row `ok`, the model's copy `use: profile`), Sweep › L
"notch" (rows read *This model*, *My library*, not *IfcBeam*), Library
after placing, New profile… (*Use in · Sweep | Cut*, *Saves to Library ›
Profiles*), the header at 1280 × 800 (eight tabs fit).

What was unclear on the way, and what happened to it:

- the drawing swept from the Library came into the model as a cutter
  (fixed: `sweep_drawing`);
- the picker's preset rows printed `basic/rectangle`, `basic/gutter`
  (fixed: profile names);
- the chip says *Drawn member · Notch 40 × 30* (M6, modelling lane);
- a saved drawing's details show only *Use in Sweep*; *Edit profile* is in
  its ⋯ menu (kept: one primary per item, as every kind);
- new words (*Use in*, *For Cut*, *New Profile for Cut…*, *Place in a
  wall*, *Save view as template…*, *Edit profile*) are English in the
  other languages until translated.
