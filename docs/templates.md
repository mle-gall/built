# Templates: one kind and its in-place editor

Technical design, branch `design/templates`, on `origin/main` 251065387
(council batch 2 merged; batches 1, 3 and 4 not yet). Inputs:
`built-publish/ux-components/` (research, concept, options, boards) and the
owner's decisions of 2026-12-03 (`decisions.md`). This is design only: no
product code changes. Section 6.1 records the one spike.

**Binding decisions.** D1 components, junction details and assemblies are
one **template** (inputs, parts, rules, record). Roles decide the use. A
role is *meets* or *part of*, and part of is exclusive, as in IFC.
D2 is option A (in place), plus B's all types side by side and C's
Parameters table. D3 says role conditions test direction, place, class,
profile or type, tag and length, and roles may share a direction.
D4 says an assembly changes its members only through a part that cuts,
including **interaction details** (a component meets an assembly's members),
always applied explicitly. D5 puts the editor before P6. D6 keeps a failing
type as a hidden, flagged draft. G4: a rule names its filing place by key.
G9: a hosted detail has *may be chosen on* and *default on*.

**Principles kept.** Built never reasons about topology and never auto-fixes
geometry. A template states terms and reports which one failed. Trade
content lives only in `addons/`. One concept is one Library kind. Old files
open, and every format change has a migration.

---

## 1. Data model

### 1.1 The record

A template is a preset row (`live/presets.rs` `Preset`) whose `values` hold
the fields below. Nothing here is new except where marked **new**.

```jsonc
{"uid": "…16 hex…", "name": "Workbench", "primitive": "component",  // "junction" | "template" (§1.4)
 "rev": 5, "record": {"class": "IfcFurniture"}, "naming": "Workbench {W}",
 "values": {
   "params": [                                    // components §1, junctions §2.5
     {"key": "W", "name": "Width", "kind": "length", "expr": "1800", "unit": "mm",
      "limits": {"range": [600, 2400]}, "group": "Size", "prompt": "", "hidden": false},
     {"key": "N", "name": "Slats", "kind": "count", "expr": "floor((W - 100) / 150, 1) + 1"},
     {"key": "drawer", "kind": "choice", "choices": ["None", "Left", "Right"], "expr": "None"}],
   "zones": {"rough": {"frame": "@opening", "at": ["-gap", 0, 0],      // new: boxes for role tests (§2.1)
                       "size": ["opening.width + 2 * gap", "host.thickness", "opening.height + head"]}},
   "roles": {                                     // detail roles, widened (§2)
     "host":  {"name": "Host", "relation": "meets", "count": "one", "required": false, "order": 0,
               "takes": "class in ('IfcWall', 'IfcCovering')", "attached": true},
     "stud":  {"name": "Stud", "relation": "part_of", "count": "many", "order": 1,
               "takes": "band == 'vertical'", "files_as": {"class": "IfcMember", "predefined_type": "STUD"}}},
   "contents": [ … box, sweep recipe, cut, child junction, Repeat; each with "when"; made parts may name "role" … ],
   "master": "<kept definition uid>", "stretch": [ … ],          // components §1
   "rule": { … the structured match rule, junctions §2.6 … },
   "checks": [ {"key": "fits", "name": "Opening under the top plate",           // new (§1.2)
                "test": "opening.height + head <= host.height - 2 * plate.height"} ],
   "ifc": {"map": [ … ]}},
 "types": {"v": 1, "columns": [ … ], "rows": [ {"id": "1200", "values": {…}, "hidden": false,
           "draft": null} ]}}                                            // draft: new (§1.2)
```

### 1.2 Fields

| Field | Meaning | Status |
|---|---|---|
| `params[]` | Inputs. `kind` is length, count, number, angle, choice, material or text. An `expr` that is a literal is a value. Anything else is a **formula**, computed and never typed by a copy. | as today |
| Scope | A parameter that is a column of the type table (by `drives`, else by key) is **Type**. Any other non-formula parameter is **Each copy**. There is no flag (components §2), and the editor's Type / Each copy / Formula switch writes these facts. | as today |
| `contents[]` | Parts: `box`, `sweep` recipe parts with `fields`, cuts, child junctions, Repeats. `when` is Show when. **New:** `role` (the role a made part files as) and `on` taking a many-role (one owned item per taken member, §3). | widened |
| `zones` | **New.** Named boxes placed in a role frame, every number an expression, read by role conditions (`crosses(rough)`). | new |
| `roles` | Keyed as today (detail roles, `values.roles.host`). **New keys:** `relation`, `count` (one or many, with `min` and `max`), `order`, `takes` (a condition), `from` (`"@wall"`: candidates are that role's assembly members), `files_as`. | widened |
| `rule` | The structured match rule (class lists, profile and type ticks, size ranges, angle). It stays because the meeting index and near misses read it term by term. The editor shows its terms as condition tokens. | as today |
| `checks[]` | **New.** Named conditions the template states, such as "the opening stays under the top plate". A failure is reported by name, and the use keeps its last good parts. `each: "<role>"` tests every taken member. | new |
| `record`, `ifc.map`, `naming` | Class, mapping data and the type name pattern. | as today |
| `types` | A `built_types::Table`. A row gains `draft: {"reason", "rev", "was_hidden"}` (D6). | widened |
| `rev` | Bumped once per Done (§4.8). Copies and uses store the rev they follow. | as today |

**Rust.** A new `live/template.rs` gives a typed, read-only view over
`Preset`, so the JSON stays the single source:

```rust
pub(crate) struct Template<'a> { pub p: &'a Preset, pub compiled: Arc<Compiled> }
pub(crate) enum Relation { Meets, PartOf }
pub(crate) enum Count { One, Many { min: u32, max: Option<u32> } }
pub(crate) enum Scope { Type, Copy, Formula }
pub(crate) struct RoleDef { key: String, name: String, relation: Relation, count: Count, required: bool,
    order: i32, takes: Option<Condition>, from: Option<String>, files_as: Option<FilesAs>, attached: bool }
pub(crate) enum Use { Placed, Applied, Assembly, Interaction }   // Library filters, derived from roles
pub(crate) struct Compiled { params: Vec<(String, Expr)>, order: Vec<usize>, conditions: Vec<Condition>, fields: Vec<Expr> }
impl Template<'_> {
    fn roles(&self) -> Vec<RoleDef>;            // sorted by order; old detail roles get main=0, joining=1, rest by key
    fn scope(&self, key: &str) -> Scope;
    fn uses(&self) -> Use;                      // none required: Placed; part_of: Assembly; many meets: Interaction; else Applied
    fn legacy_primitive(&self) -> Option<&'static str>; // §1.4
}
```

`Use` is never stored. It is what the Library filters by (*Placed alone*,
*Applied at meetings*, *Assemblies*, *Interactions*), so there is one kind
and four filters.

### 1.3 How today's objects map

| Today | As a template | Copies, uses |
|---|---|---|
| Component (`primitive: component`, registry `components`) | as is: no required role, or `roles.host` meets, attached | `ext["built.component"]` unchanged |
| Junction detail (`primitive: junction`, `ext["built.presets"]`) | as is. Roles `main`, `joining`… become one meets role each. The match rule stays. | junction rows unchanged |
| Hosted role (`values.roles.host` with `class`, `sill`; the plan symbol is a `plan_symbol` part, docs/documentation.md §2) and the hosted detail (meeting `hosted`) | host is a meets role, `attached: true`. The detail stays a separate template, because what a host gets cut by is the detail's (components §2a). G9's two fields go on the detail: `may_choose_on`, `default_on`. | unchanged |
| Assembly role rule (`structure.assemblies` entry and built-in Stair) | a template with part-of many roles. Each `{key, label, when: band, class…}` becomes `{relation: part_of, count: many, takes: "band == '<band>'", files_as: {…}}`. `tags` and `classes` (which groups are this assembly) become `rule.assembly` = `{tags, classes}`, and `class` becomes `record.class`. | group membership, as today |
| Member role rule (`structure.roles`, a preset's `values.roles`) | **not** a template: it is the fallback for members in no assembly (general-base, Member roles). It gains the same `takes` field (§2.1). | `ifc.role` unchanged |

### 1.4 Store, file format and migration

**One store.** Every template lives in the live table's presets
(`LiveTable.presets`, saved in `ext["built.presets"]`, journalled). The
registry's `components` map (`component.rs` `template()`) is read on open
and moved in memory. `component_template_set` writes the presets table.
`structure.assemblies` entries are converted in memory on open
(`roles::model_assemblies` → `template::from_assembly`). The built-in Stair
becomes a bundled template in `starter.builtpreset`, with the same key.

**Save in the oldest form that means the same.** On save,
`Template::legacy_primitive()` decides:

| Template holds | Saved as | `requires` |
|---|---|---|
| no roles, or one optional host role, and no new fields | `primitive: component`, also mirrored into registry `components` for older builds | none |
| one-count meets roles only, and no new fields | `primitive: junction` | none |
| an assembly converted from `structure.assemblies` and not edited | the old `structure.assemblies` entry | none |
| anything else: part-of roles, many-roles, `takes`, `zones`, `checks` | `primitive: template` | `built.templates.v1` |

A junction row binding many-roles stores them in a new field, `takes:
{"crossed": [binding…]}`. `roles` is never repurposed (built-format.md,
Stability). Any such row adds `built.templates.v1`. An older build then
refuses the file and names the feature, instead of evaluating a pattern
without its members. Other additions are additive with no `requires`:
`draft` on type rows (an older build shows the row as hidden), `role` on
contents, `may_choose_on` and `default_on`, `Manual.values` (§5).

**Field names.** A role's condition is `takes`, never `when`. In assembly
rules today `when` is a band word, and an older build validates it as one
(`roles.rs` `Rule::validate`). Reading `when: "vertical"` as
`takes: "band == 'vertical'"` happens in memory, and the entry is written
back unchanged until it is edited.

**Tests.** A corpus file per primitive goes in
`tests/fixtures/built_format/templates/`. Persistent-ids §5.6 names this
corpus, but it does not exist on main yet, so this work starts it. The
files are a component, a detail, a hosted
door, an assembly rule and a Stair group. Each must open, evaluate equal to
its saved state (stamps), and round-trip byte-stably when nothing is
edited.

---

## 2. Roles

### 2.1 Condition grammar (extends `live/expr.rs`)

The grammar is `expr::condition` (comparisons, `and`, `or`, `not`,
parentheses, quoted texts against choices) with three additions:

| Addition | Example | Meaning |
|---|---|---|
| `in (…)` | `class in ('IfcMember', 'IfcBeam')`, `at in ('bottom', 'top')` | equal to any listed value (texts ignore case) |
| `has` | `tags has 'Fire rated'` | a fact with many values contains one |
| zone tests | `crosses(rough)`, `inside(rough)`, `touches(rough, 5)` | the candidate's **stock** axis segment against a zone of §1.2. Stock is read before results, so there is no cycle (junctions §3.1). |

A many-role is read in checks as `<role>.count`, and as `<role>.<dim>`
inside an `each` check.

**Facts.** The engine evaluates against a trait, not maps:

```rust
pub(crate) trait Facts {
    fn number(&self, name: &str) -> Option<f64>;          // length, width, height, angle, role dims, params
    fn text(&self, name: &str) -> Option<Cow<'_, str>>;   // band, at, class, predefined_type, object_type, type, item, role, template
    fn set(&self, name: &str) -> Option<&[String]>;       // tags
    fn zone(&self, f: ZoneTest, zone: &str, tol: f64) -> Option<bool>;
}
pub(crate) struct Condition { /* parsed once */ }
impl Condition {
    pub fn parse(text: &str) -> Result<Self, ParseError>;           // ParseError { at: usize, expected: String }
    pub fn eval(&self, f: &dyn Facts) -> Verdict;                   // Verdict::Pass | Fail { term: Range<usize>, said: String }
}
pub(crate) fn complete(text: &str, cursor: usize, vocab: &Vocabulary) -> Vec<Completion>;
```

`Fail.term` is the smallest failing comparison, worded by its operands
("Plate: at is middle, not bottom or top"). This is the near-miss wording
the council batch 2 merge already uses for structured rules. The existing
`expr::condition(text, numbers, texts)` stays as a wrapper over a
map-backed `Facts`, so Show when callers are unchanged.

**Member facts** (`roles::MemberFacts`, read from stock and record):

| Fact | Source |
|---|---|
| `band` | vertical, horizontal or other: `roles::band` with the rule's tolerance |
| `at` | bottom, top, start or end, from the member's place in the assembly group's own box: within `tolerance_mm` (default 5) of that face. Otherwise `middle`. |
| `class`, `predefined_type`, `object_type` | the record |
| `type`, `item` | the type id and item uid (`TypeRef`), for profiles and components alike |
| `profile` | the profile library key or family |
| `tags` | tag keys and labels |
| `role` | the role it already has (for `from` roles in interactions) |
| `template` | the uid of the template the element is a copy or use of |
| `length`, `width`, `height`, … | `junction::stock` dims (types' columns included) |

### 2.2 Evaluation order

1. **One-roles** of an applied template are bound by the person's picks
   (Junction tool, the place tool's host) and checked against `takes` and
   `rule`. A failing one is a near miss, worded by `Verdict::Fail`.
2. **Many-roles with `from`** take candidates from the bound assembly's
   members. Without `from` they use the meeting index around the `meet`
   frame, clipped by the role's zone when its `takes` names one.
3. **Part-of roles** (an assembly): each member is tested against the roles
   in `order`, and the first that takes it wins. A manual role
   (`ifc.role`) still wins over every condition.
4. **Checks** run last, after parameters, in order. All failures are
   reported, not only the first.

Conditions are compiled once per template rev (`Compiled`). Facts are read
lazily and cached per member stock hash.

### 2.3 Conflicts

| Case | Result |
|---|---|
| Two part-of roles take a member | the first in `order` wins. The role table shows "also taken by Nogging" as information, not a problem. |
| A member is inside two assembly groups | the nearest holder decides (`Member::holders`, as today). Part of is exclusive by construction, because membership is tree containment. |
| *Make assembly from selection* on members of another assembly | refused per member ("SW-S3 is part of Stud wall 2"), with *Move them here* as a separate explicit choice |
| A meets role and a part-of role on one element | allowed. A stud is part of its wall and meets a door's interaction detail. |
| Two attached meets roles on one element (two hosts) | refused. A hosted copy has one host (components §2a). |
| A many-role over its `max` | the use turns `outside` with the term ("Crossed: 4 members, at most 3") |

### 2.4 "No role"

An assembly member no role takes keeps its class, files under the
assembly's node with no role node, and is listed in the assembly's record
as `unassigned`. The Problems panel groups it by cause, using batch 2's
grouping, with *Select*, *Isolate* and *Add a role…*. Nothing guesses.
`template_roles(scene, assembly)` returns, for each role, its count and
members and the No-role list, which is the data of board A7.

### 2.5 Part of and meets

| | part of | meets |
|---|---|---|
| Count per element | one whole | any number |
| In the model | the element is a child of the assembly group | a junction row binds it; the element stays where it is |
| May change the element | never (D4). It files and classifies. | only through owned cuts in the template's contents |
| IFC | `IfcRelAggregates`, whole = the assembly's class from `record` | `IfcRelConnectsWithRealizingElements`, or `IfcRelVoidsElement` and `IfcRelFillsElement` for an opening |
| Undo | grouping is one step, and so is ungrouping | apply and remove are one step each |

---

## 3. Interaction details (D4)

### 3.1 Shape

An interaction is an applied template whose roles are:

- a **component** role: one, meets, usually `attached`, so the copy is
  hosted;
- an **assembly** role: one, meets, taking the assembly group by `rule.assembly`
  or `template == '<uid>'`;
- one or more **taken** roles: many, meets, `from: "@<assembly role>"`,
  with `takes` naming a zone (`role == 'stud' and crosses(rough)`).

Its contents are ordinary junction contents, plus two widened forms:

| Content | Writes | Owned uid |
|---|---|---|
| `{"key": "stud_cut", "on": "@crossed", "row": {"kind": "cut", "cutter": {"zone": "rough"}}}` | one cut row on **each** taken member, using the existing cut stack (a Repeat copy becomes a plain solid cut target, general-base "Junctions along a Repeat") | `h64(junction:v1:<row>:<key>:<member uid>)` |
| `{"key": "king_l", "member": {"into": "@wall", "role": "stud", "type_of": "@crossed", "path": [[…], […]]}}` | a sweep member placed **inside the assembly group** (part of it, filed by its role), owned by the junction (`junction` field) | `h64(junction:v1:<row>:king_l)` |

Path points are expressions in a role frame, as plate parts are today.
`type_of` copies the profile type of the first taken member, so an added
stud is the same section as the others without naming a trade size.

### 3.2 Applying

Interactions are always explicit:

- **At placement.** The place tool's chip for a hosted component lists the
  hosted details the host takes (`hosting::hosted_choices`), with
  interactions among them. The last one picked for this host template is
  shown on the chip and stays visible. Esc sets *None*.
- **On an existing copy.** The inspector's *Hosted detail* menu
  (`set_hosted_detail`), or the Junction tool on the copy and the
  assembly.
- **`default_on` (G9).** An interaction is never a default. `Preset::check`
  refuses `default_on` on a template with many-roles.
- **Verb.** `template_apply(history, template, roles: {key: binding}, values)`
  is `junction_apply` widened, and runs as one History step.

### 3.3 Re-evaluation

The junction depends on the stock of the component, the assembly and every
candidate member (`Key::Stock`). Each pass re-derives the taken sets from
`takes`:

- a member entering the zone (the door moved, a stud added, a Repeat count
  changed) gets its cut in the same step;
- a member leaving it loses its owned cut, because its derived uid is no
  longer produced, and its uncut stock returns;
- added members re-size from their expressions;
- early cut-off (junctions §3.1): moving a stud the zone never reaches
  dirties nothing.

### 3.4 When it stops fitting

The states are junctions §3.3. **Outside**: a one-role fails `takes`, a
count leaves its range, or a check fails. Parameters, **and the taken
sets**, freeze at their last good values. Frames still follow. The record
names the term: "Door frame · Stud wall: *Opening under the top plate*
fails, 2,310 + 150 > 2,400 − 90". Ways out are data edits only: another
detail, edit the template, or Release. **Lost**: the component or the
assembly is gone, and the parts are kept. An informational note, not a
failure, says when a cut leaves a member in two pieces ("SW-S4: 2 pieces";
see open question 4).

### 3.5 Undo, remove, release

Apply is one step. Remove is one step that deletes the junction, its owned
cuts and its added members, so the assembly's members are exactly as before
(they were only ever cut by owned rows). Release bakes as junctions §7:
cuts become ordinary cut rows, and added members stay as ordinary members
of the assembly, keeping their uids.

### 3.6 Three cases

Each case is pack data (CC0, `addons/`). The engine only sees the shapes
above.

| | Door in a stud wall | Duct through a joist floor | Window in a curtain-wall grid |
|---|---|---|---|
| Component role | `opening`: one, attached | `duct`: one, meets, not attached (the duct crosses, it is not hosted) | `window`: one, attached |
| Assembly role | `wall`: `rule.assembly.classes: [IfcWall]` | `floor`: by template uid | `grid`: `classes: [IfcCurtainWall]` |
| Taken roles | `crossed`: `role == 'stud' and crosses(rough)`; `bottom`: `role == 'plate' and at == 'bottom' and crosses(rough)` | `joists`: `role == 'joist' and crosses(passage)` | `transoms`: `role == 'transom' and crosses(frame)`; `mullions`: `role == 'mullion' and inside(frame)`; `panels`: `class == 'IfcPlate' and crosses(frame)` |
| Zone | `rough` in the opening's frame: the opening plus `gap`, up to the head | `passage` on the duct's axis at the floor: `duct.width + 2 * clearance` square | `frame` in the window's frame: its outline plus `gap` |
| Parameters | `gap`, `head` (Type) | `clearance`, `method` (choice: Hole, Trim), `ratio` | `gap`, `head_transom`, `sill_transom` (choices: Yes, No) |
| Cuts | `stud_cut` on each crossed stud by the zone; `plate_cut` on the bottom plate | `hole` (the `hole` cutter, Ø = `duct.width + 2 * clearance`) on each joist, `when: "method == 'Hole'"`; `trim` by the zone when Trim | transoms and panels cut by the zone |
| Added members | king and jack studs either side, and a header (role `header`), all `into: "@wall"`, `type_of: "@crossed"` | when Trim: two trimmers (`into: "@floor"`, role `trimmer`) and child hanger details at their ends | head and sill transoms (`into: "@grid"`, role `transom`), `when` their choice is Yes |
| Checks | `fits`: `opening.height + head <= wall.height - 2 * bottom.height`; `crossed.count <= 3` | `each: joists`: `duct.width + 2 * clearance <= ratio * joists.height`, reported per joist ("J-14: 180 > 0.33 × 220") | `mullions.count == 0` ("GR-M3 runs inside the window frame"); no mullion is cut |

The curtain-wall case shows a check where a person might expect a fix. A
mullion inside the frame is reported and never trimmed, because cutting it
would be a structural decision the pattern did not state.

---

## 4. The in-place editor

### 4.1 Entering

A double-click on a copy (or *Edit template* in its context menu) calls
`template_edit_begin(history, placement) -> session`. The session holds:

```rust
pub(crate) struct EditSession { uid: String, template: String, base_rev: u64, working: Preset,
    copy: String, def: String /* the copy's private working definition */, ops: Vec<SessionOp>, history_mark: usize }
```

- The copy is given a **private definition**, `build(working, copy
  values)`, with the master's drawn geometry as editable children. Edit
  context, breadcrumb, fading, Cancel and Done are today's group edit
  (`model/edit_context.rs` `begin_group_edit`).
- Details and assemblies open at a use: a junction marker, or the assembly
  group. A use is how a template with required roles is tried in real
  context (option A, junctions §6.3). Authoring a detail from nothing
  stays capture.
- A Repeat copy or a linked file's copy opens its source, saying so (§5).

### 4.2 The template as the inspector's focus

With nothing selected inside, `group_edit.rs` makes the session the
inspector's focus. A new `inspector/template.rs` shows Parameters, Roles,
Types (a summary row that opens the drawer) and Record, as on boards A1–A7.
With a part selected, `inspector/parts.rs` shows its numbers, any of which
takes `=`, and its Show when. All edits call
`template_edit_op(session, op)`. Ops include `param_add`, `param_set`,
`param_rename`, `param_remove`, `param_scope` (Type, Each copy, Formula),
`part_field`, `part_when`, `role_set`, `zone_set`, `check_set`,
`record_set` and `type_row_set`. Each op edits `working`, rebuilds the
private definition, and returns the inspector data. Keys are stable: a
rename changes `name` only, as tags have since f745ec85c.

### 4.3 A parameter from a dimension

Inside a session, the Dimension tool (`tools/adapters/dimension_tool_api.rs`)
places a dimension between two parallel faces of the copy. Its value field
(`ui/value_field.rs`) then takes a **name** as well as a number. Typing
`Width` or `W` calls `template_param_from_dimension(session, a, b, name,
moves)`. `moves` is the second face picked by default, the first on Tab,
and both on S (options.md Q4):

- it makes or reuses the parameter (`kind: length`, value = the measured
  distance, Scope Each copy until the person says Type);
- it adds a stretch plane halfway between the faces, normal along the
  dimension, side from `moves` (components §2, the stretch-plane tool's
  data);
- the dimension shows as a tree row and on the geometry while the session
  is open, and nowhere else (options Q3).

A typed number on a named dimension sets the parameter. Faces that are not
parallel are refused with the reason.

### 4.4 Formulas and completion

A value starting with `=` is a formula (`expr`). `template_complete(template,
text, cursor, context)` returns parameters, role dimensions (`host.thickness`),
functions with their signatures, and for conditions the facts and the
values seen in the model (classes, tags, choices). The field shows the
result at the copy's values, and on hover at every type. A parse error is
shown at its position. A cycle is named with its path, as
`expr::validate` does today. An invalid formula stays in the field but is
never committed: Done lists it with *Done without it* (§4.8).

### 4.5 Show when tokens

A part's `when` is shown as chips over the stored text: parameter, test,
value, and `and` / `or`. Text the chips cannot show (nested `not`, a
function) appears as one raw chip that opens the text. The stored text is
the only truth.

### 4.6 Types drawer, all types, Try all

The bottom drawer holds `library_view/types.rs`'s table (the Library's Types
editor, not a second one), with two tabs:

- **Types**: one row per type. Columns are Type parameters, and formulas
  show their result greyed (`computed`). Hovering a row shows that type on
  the copy (`template_preview(session, type_id)`, a private definition, not
  undoable). Enter moves the copy to the type.
- **Parameters** (from C): every parameter as a row with its key, name,
  kind, scope, value or formula, limits and group. It is the long-list
  view, and its edits are the same ops.

**Lay out all types** (from B), a toggle: `template_layout(session)` builds
each type's definition and shows them side by side, beside the copy along
its x axis. They are ghost placements in an overlay. They are not in the
document, and there is one per distinct value key. A failing type shows
as a red box with its reason. The layout is capped at 64 types and built
progressively (§6.3).

**Try all** (`component_try`, widened to `template_try(session)`) tries
range ends, choices, every type, every role dimension's rule range (for
applied templates), and the checks. Each failure names the part or check,
the term and the limit. No geometry is built unless the layout is on.

### 4.7 Drafts (D6)

A type that fails while the session is open is marked at Done: the row gets
`hidden: true` and `draft: {reason, rev, was_hidden}`. Pickers skip it. The
drawer shows it with an amber flag and its reason, and copies already on it
keep their last good definition, as `outside`. When a later Done finds it
passing, the draft is cleared and `hidden` returns to `was_hidden`. A
template whose every type fails still files. Each copy keeps its last
definition and the Library row says "all types are drafts".

### 4.8 Done and Cancel

- **Done** (`template_edit_done(session)`): it checks `working`
  (`Preset::check`, `template_try`), marks drafts, lifts drawn geometry into
  a **new** master (un-stretching by the copy's values: stretch is a
  per-side translation, so it inverts exactly for geometry outside the
  plane's gap, and geometry inside the gap is filed by its side and listed
  in the toast), bumps `rev`, and re-evaluates every copy and use. The
  steps since `history_mark`, including geometry steps drawn inside, are
  composed into **one** History step, "Edit Workbench (rev 5 → 6)",
  using History's session grouping (`doc/history.rs` `group_start` and
  `close_group`). One ⌘Z restores the old rev, the old master and every
  copy.
- **Cancel** drops `working` and undoes back to `history_mark` without
  leaving a step. Inside the session, ⌘Z steps back one op or one geometry
  step.
- A copy whose current type fails stays on its last definition as
  `outside`, never moved to another type. The Done toast counts them:
  "3 copies keep their last shape · 1 draft".

### 4.9 What other copies see

Nothing changes for them until Done: they keep their definitions, and the
working definition is the edited copy's alone. Their tree rows carry a
quiet *editing* mark. The status line says "Workbench · 3 copies follow on
Done". With a pack template (read-only), the session opens on a model
duplicate made at the first edit, as Library details are duplicated today.

---

## 5. Repeat interplay (I6, I7)

**I6: a source that hosts or carries details.** A Repeat repeats what its
source **contains**:

| On the source | Copies get |
|---|---|
| A detail whose roles all lie inside the source (a truss with its gussets) | the detail, per copy, as today (junctions §2.8, case 1). Each copy's assembly and IFC connections take derived uids. |
| A detail or hosted copy that meets something outside the source (a door hosted in the repeated wall) | **nothing.** Copies are cut from the source's stock without that detail's cuts (`repeat.rs` `along_this`, widened to "owned by a junction with a role outside the source"). |
| To repeat both | repeat a group holding wall and door (all roles inside), or apply the detail **along** the Repeat (junctions §2.8, case 2), explicitly |

Today's silent result (copies with the hole and no door) goes away. Batch
3's IFC fix (one `IfcOpeningElement` per copy that carries a cut) applies to
the group case.

**I7: per-copy values on a Repeat copy.** These use the driven-edits model
(`live/driven.rs`). `Manual` gains `values: Map<String, Value>`, and
`Edit` gains `SetValues { copy, values }`. `Follow(copy)` already clears
the entry.

- `component_info` resolves a Repeat copy through `repeat/copies.rs`
  `address`. Its values are the source's, overlaid by `manual[copy].values`.
  The inspector shows them as *Set here · Follow source*, and an
  untouched value shows *follows its Repeat's source*. *Unknown
  placement* is gone.
- Copies with equal resolved values share one definition (`value_key`), so
  the Repeat instances one definition per distinct key, not per copy.
- Type changes on a copy are values too, and `type` is a key in
  `values`.
- A copy the Repeat no longer makes keeps its entry for review
  (`Manual.review`, as positions do today).

---

## 6. Performance

### 6.1 Spike: what evaluation costs

A scratch crate compiled `live/expr.rs` unchanged (release, M5 Max) and
timed it. Nothing was committed.

| Operation | Cost |
|---|---|
| `expr::field` (parse + evaluate), typical part field | 235 ns |
| the same, pre-parsed | 30 ns |
| `expr::condition`, 3 terms with a choice | 395 ns |
| `expr::resolve`, 20 chained parameters | 5.7 µs |

Parsing is about 8× the evaluation, so **compile once per rev**
(`Compiled`, cached by `(uid, rev)` in `TemplateCache` beside
`LiveTable.presets`). At ride scale, resolving 5,000 copies goes from about
29 ms to about 5 ms. Testing 10,000 members against 4 roles goes from about
16 ms to about 2 ms.

### 6.2 Caching by value

- **Per copy**: resolve only, compiled at about 1 µs.
- **Per distinct value set**: one definition (`value_key`). The key moves
  from `rev` to a **geometry hash** of the template (params, contents,
  stretch, master, zones). A Done that edits only the record, names or
  mapping rebuilds no geometry. Old keys stored in files are only
  rebuilt once, so this is not a format change.
- **Per member**: facts are cached by stock hash. Conditions are
  re-tested only for members whose stock, record, tags or holders
  changed. That is today's "groups touched" cost (general-base, Assembly
  role rules).
- **Interactions**: candidates come from the assembly's members or the
  meeting index, clipped by the zone's box (`O(log n + k)`). Owned items
  keep derived uids, so re-expansion diffs by key (junctions §3.2).

### 6.3 Budgets (release, ride model open, measured by `BUILT_PERF=1` tests)

| Case | Target |
|---|---|
| A session op on one copy: resolve and rebuild the private definition (box and sweep parts; a master up to 50k faces) | < 16 ms |
| Hover a type in the drawer (preview definition) | < 16 ms, or the previous frame kept |
| Try all, 40 types, no geometry | < 5 ms |
| Lay out all types, 40 types | first 8 in < 50 ms, the rest progressively |
| Done on a template with 2,000 copies in 40 value sets | < 150 ms to committed, with a progress toast past 200 ms |
| Re-derive roles after grouping 500 members into an assembly | < 10 ms over the grouping |
| Move a door hosting an interaction (5 taken studs, 3 added members) | < 16 ms (junction member budget) |
| A step touching no template input | < 0.1 ms over today |
| Open a file with 5,000 copies and 200 interactions | stamps only, < 30 ms over today |

---

## 7. Implementation slices

Order runs top to bottom. Slices on the same wave line can run in parallel,
because their files do not overlap. **Fmt** marks the slices that change
the file format.

| # | Slice | Size | Owns (files) | Needs | Fmt |
|---|---|---|---|---|---|
| 0 | Council batch 1 (G1, G2, G8, G16, E4, E5): driven numbers keep cuts, transforms, units, polylines; mixed values editable | M | `live/component.rs`, `inspector/component.rs`, `library_host/components.rs` | — | no |
| 1 | **Conditions**: `Condition::parse` and `eval`, `Facts`, `in`, `has`, zone tests, `Verdict::Fail` terms, `complete`; `condition()` kept as a wrapper | S | `live/expr.rs`, new `live/expr/complete.rs` | — | no |
| 2 | **Template core**: `live/template.rs` view, `Compiled` and `TemplateCache`, one store (registry `components` moved in memory), `legacy_primitive` writer, session verbs (`template_edit_begin`, `template_edit_op`, `template_edit_done`, `template_edit_cancel`), `template_param_from_dimension`, `template_try`, `template_layout`, `template_preview`, `template_complete`, `checks`, type-row `draft`, geometry-hash `value_key` | L | new `live/template.rs` and `live/template/session.rs`, `live/component.rs`, `live/presets.rs`, `rust/built_types` (Row.draft), `doc/history.rs` (session close only) | 0, 1 | additive (`draft`) |
| 3 | **Roles as conditions** (FL6): `takes` on member and assembly rules, several roles per band, `MemberFacts`, `at`, No role state, `template_roles`; role inspector without the fixed `BANDS` and `MEMBER_CLASSES` | M | `live/roles.rs`, new `live/roles/facts.rs`, `inspector/role.rs`, `inspector/rule.rs` | 1 | additive (`takes`) |
| 4 | **In-place editor UI**: template focus, parameter rows, `=` fields with completion, Show when chips, Types drawer with Parameters tab, Lay out all types, Try all, drafts, Done and Cancel | L | new `inspector/template.rs`, `inspector/parts.rs`, `group_edit.rs`, `ui/value_field.rs`, `tools/adapters/dimension_tool_api.rs`, `library_view/types.rs`, `ui/kit/type_list.rs` | 2 (API frozen by protocol fixtures) | no |
| 5 | **Repeat interplay**: I7 `Manual.values`, `Edit::SetValues`, Repeat copies in `component_info`; I6 `along_this` widened | M | `live/driven.rs`, `live/repeat.rs`, `live/repeat/copies.rs`, `component_info` in `live/component.rs` (after 2 merges) | 2 | additive (`Manual.values`) |
| 6 | **Assemblies as templates**: `relation`, `count`, `order`, `files_as`, `from`; `structure.assemblies` and Stair converted on open; *Make assembly from selection* (`template_adopt`); one Library kind with Use filters; IFC type objects for assembly uses | M | `live/template.rs` (roles part), `live/roles.rs` (assembly lookup), `library_host/components.rs`, `library_collections.rs`, `formats/ifc/export.py`, `resources/presets/starter.builtpreset` | 2, 3 | **yes** (`primitive: template`, `built.templates.v1`) |
| 7 | **Interaction details**: many-roles on junction rows (`takes` bindings), zones, per-member owned cuts, members added into the assembly, `template_apply`, re-derivation, freeze when outside, remove and release; hosted-detail menu lists interactions; refuse `default_on` | L | `live/junction.rs` (expansion), new `live/junction/interaction.rs`, `live/junction/hosting.rs`, `live/meetings.rs` (candidate query), `formats/ifc/export.py` (connections, after 6) | 2, 3, 6 | **yes** (`takes` on rows) |
| 8 | **Example add-on**: CC0 interaction patterns for the three §3.6 cases, as test fixtures and an add-on | S | `addons/<new pack>/`, `tests/fixtures/templates/` | 7 | no |

Waves: **W1** 0 ‖ 1 → **W2** 2 ‖ 3 → **W3** 4 ‖ 5 → **W4** 6 → **W5** 7 ‖ 8.
Slices 1–4 are the editor D5 puts before P6. With 5, they settle FL7, E6,
I6 and I7. 6 and 7 can follow P6.

**Tests each slice adds**

| # | Tests |
|---|---|
| 1 | grammar: `in`, `has`, zone tests against a fake `Facts`; failing-term ranges and wording; every existing `condition_tests` case unchanged; `complete` lists parameters, dimensions, facts and functions at the cursor; a 512-character limit |
| 2 | each primitive round-trips through `legacy_primitive` byte-stably (corpus §1.4); registry `components` opens into presets; a session Done is one undo step that restores rev, master and copies; Cancel leaves no step; parameter from a dimension makes a plane that keeps every type valid; a failing type becomes a hidden draft and recovers; a record-only edit rebuilds no definition; `TemplateCache` hit on the second resolve; budget tests for rows 1, 3 and 5 of §6.3 |
| 3 | a stud wall (Stud upright; Plate level `at` bottom or top; Nogging level) validates and derives (FL6's failing case); first match wins; a manual role wins; No role is listed, never guessed; old band-only rules read unchanged and are written back unchanged; 200-member rotate budget kept |
| 4 | inspector snapshots for boards A1–A7 states; `=` completion; Show when chips round-trip raw text; drawer hover preview leaves the document unchanged; window test: double-click a copy, add Width from a dimension, Done, ⌘Z |
| 5 | per-copy value on a Repeat copy, then Follow source; equal values share a definition; a hosted door on a repeated wall leaves copies uncut; a wall-and-door group repeated gives per-copy openings (with batch 3's IFC test) |
| 6 | a converted Stair matches today's IFC output; *Make assembly from selection* moves nothing and keeps GlobalIds (`guid` written, as capture does); a member of another assembly is refused; a file with a template refuses in a build without `built.templates.v1` (simulated); Library filters |
| 7 | for each §3.6 case: apply, move the component (cuts follow, taken set re-derived), resize past a check (`outside`, sets frozen, term named), remove (members byte-equal to before), release, undo of each; a Repeat-generated stud entering the zone gets its cut; budget row 7 |

---

## 8. Open questions for the owner

Each question has a recommendation.

1. **Files from this build in the previous build.** Should a file whose
   templates use only today's features open in a build from before this
   work? *Recommended: yes. Save in the oldest form that means the same
   (§1.4), and require the new feature only for what an older build would
   evaluate wrongly.*
2. **I6: what a Repeat's copies get from a source that hosts.**
   *Recommended: what the source contains. A detail that meets something
   outside the source stays on the source. Repeating both means repeating
   a group that holds both, or applying the detail along the Repeat
   (§5).*
3. **I7: per-copy values on a Repeat copy.** *Recommended: allowed, as a
   hand value with Follow source (driven edits). Copies with equal values
   still share one definition.*
4. **A cut that leaves a member in two pieces.** Is it one element with two
   bodies, reported as information, or should a template be able to say
   "split it into two members"? *Recommended: one element, reported. A
   split changes element counts in schedules and IFC, and that deserves
   its own decision.*
5. **A member a pattern's cut removes entirely.** Should it stay as an
   element with no body (flagged), or may the template mark it *left out
   while this detail applies* (not exported, shown ghosted, back on
   remove)? *Recommended: the second, as an explicit content kind, never
   a deletion.*
6. **The default for an interaction.** Should an interaction never be
   offered by default (§3.2), or may a person set it for new placements
   in one model ("Use for new copies on this assembly")? *Recommended: the
   model-level choice is allowed when the person sets it. Packs can never
   ship it as a default.*
7. **Editing a pack template in place.** Should the first edit make a
   model duplicate silently (said in the toast), or ask first?
   *Recommended: duplicate and say so in the toast, with one-step undo.*
8. **Library word for interactions.** Should Use filters read *Placed
   alone · Applied at meetings · Assemblies · Interactions*, or should
   interactions sit under *Applied at meetings*? *Recommended: their own
   filter, because people look for them from the component, not from a
   meeting.*
