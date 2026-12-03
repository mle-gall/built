# Council review 2026-12-03: index and fix batches

Four lenses reviewed the merges from `49c2b0790` to `c2c5a6c81` (driven edits, cut profiles, parametric components 1–2, repeat refs, junction faces, drawn faces, hosting-2) before sheet sets and schedules (P6):

- [flows](council-1203-flows.md): can a person obtain real results, and how efficiently (FL1–FL14)
- [exposure](council-1203-exposure.md): where each concept meets the person, and whether it holds together (E1–E16)
- [interplay](council-1203-interplay.md): features used together; undo, save, reopen, IFC, schedules, load (I1–I9)
- [generality](council-1203-generality.md): special cases and trade data in code; earlier audit rows (G1–G16)

55 findings: 51 confirmed, 4 suspected.

## Fix batches (one lane each, grouped by the files they own)

| Batch | Rows | Theme |
|---|---|---|
| 1 Components and parameters | E3, E2, E4, E5, E12, E13, E14, I3, G1, G2, G8, G16, G12 | edits that change saved data the person did not touch; Drive from keeps cuts and placement; swap replaces what the item gave |
| 2 Junctions say what failed | FL1, I5, FL8, I4, E10, E7, G6, G5, G15, FL14, FL9, FL11, FL12 | the meeting is re-tested on every change; every failed state names its term and element; Problems groups by cause; faces known by key |
| 3 Hosting, IFC and schedules | I1, I8, I2, G3, G7, G10, G13 (+ decisions on G9, G11, I6) | any element fills an opening in IFC; schedules carry the type; hosts are occurrences (nested, Repeat copies); a frame and depth per cut |
| 4 Repeats, references and roles | FL2, FL3, FL4, FL5, E15, FL13, E1, E11, G4, FL10, E9 (+ decisions on FL6, I7) | ends on faces are anchored; a Repeat's run is its extent and it offers its source's details; copy overrides shown on the copy; role rules keep unedited fields |
| docs | I9 | setup builds with the venv's Python |

Decisions waiting on the owner: FL6, FL7/E6, I6, I7, E16, G4, G9, G11, G14 (see each report).
