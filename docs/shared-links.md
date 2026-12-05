# Shared linked documents

Opening a source tab and placing that source in two composites should create one editable model and three views. A source transaction updates both composites before a save. Saving acknowledges a disk revision and changes the source's dirty indicator. It schedules zero geometry reads, bakes or uploads.

## 1. Document and mount ownership

Today `model/links.rs::definition_key` combines path, selector and nesting policy. `model/link_io.rs::read_definition` and `links.rs::install_definition` install host-named layers, paint and meshes. `model/link_meshes.rs::LinkMeshes` can reuse unchanged members on reload. `link_subset.rs::LinkSubset` even keeps two sets of children for undo. Share *upstream* of these operations, before allocating host-specific geometry.

Proposed process-wide types, owned on the model thread:

| Type | Contents |
|---|---|
| `DocumentRegistry` | Index from canonical absolute path to runtime `DocId`, secondary index from filesystem identity (device, inode where available), in-flight acquisitions and weak subscriber lists. |
| `DocumentEntry` | One scene/store, template store, history, saved content token, observed disk version, monotonic generation and journal sequence, coverage of loaded archive members. An untitled document starts with a runtime ID alone. |
| `MountSpec` | Host-owned wrapper UID, relative source locator, transform, source selector, include-nested flag. Host-local presentation overrides live in its link registry. |
| `MountView` | Lease on source entry, filtered occurrence index and revision cursor. Each viewport owns its camera, selection, resident buffers and pick table. No source group ever acquires a host parent. |

**Acquire.** Route file-open, session restore, link, relink and API entry points through `acquire(locator, demand)`. Resolve relative paths against the declaring document. Use realpath and check device/inode to coalesce hard links. Re-stat on reuse, including after atomic writes. An atomic replace at one path preserves that path's live handle and reindexes its inode. If a hard-link alias still names the old inode, split consumers according to their recorded paths at reconciliation, keeping outstanding edits with the editor's path. Missing paths retain a normalized locator for retry. Embedded archive document IDs qualify saved references but copies at independent paths may carry the same ID. Concurrent opens join one load and publish a complete revision on the model thread. Save As acquires the destination identity only after a successful write, moves the editor there and leaves old-path mounts following their original file. An already edited destination needs conflict resolution before adoption.

**Release.** Tabs and active mount edges own leases. On the last release unsubscribe the watcher, cancel outstanding jobs, drop history, indexes and CPU payloads, and retire view resources after their GPU fence. The registry indexes and undo commands hold no strong source leases. Closing a source tab with surviving mount leases releases only its editor/view after the close decision in §4.

**Traversal.** `file_links.rs::igz_load_links(include_links=false)` reads and preserves descriptors without acquiring external documents. Enabling links later expands them. Each enabled traversal edge honors its own `include_nested` and the ancestor policy. A geometry-only edge skips all descendant link wrappers, including packed ones. A full edge traverses selected subtrees, composing transforms in f64. Track document identities on the current ancestry stack, show a diagnostic at a back edge and stop there before taking a lease. A diamond produces two occurrence paths to the same entry. Keep mount leases in the traversal rooted at a tab (or other explicit consumer), with weak back-references from entries. Two tabs rooted at opposite ends of a cycle can then release independently. Keep subscriptions on reachable acyclic paths only and repeat the check on relink/reload. Use `link_scan.rs` summaries for discovery and `link_tree/{build,mount}.rs` for the tree projection. Tree labels are display values.

**Partial to full.** Index placement metadata, ancestor transforms and member locations once. Evaluate the existing UID or facet selector on source metadata, include selected descendants once and preserve skipped ancestor transforms. Only a full selector includes loose geometry. Materialize the union of demanded definitions, by source UID, including dependencies. Reevaluate filter membership when relevant attributes change. An editor requires full coverage. Join pending reads and hydrate missing members from the same disk generation before enabling editing. Preserve existing objects, identities, mounts and their selectors. A changed stamp restarts promotion from a coherent version. A failed promotion leaves prior mounts usable. A format without member-level reads may decode once into a full entry and use the same projections. Undoing a subset edit reinstates its selector against the *current* source.

## 2. Identity, names and editing rights

Resolve host-facing labels through `LinkNamespace(host, source locator)`. Store tag/folder overrides by source key (available since f745ec85c), material bindings by persistent material UID and paint references by those material bindings. Resolve name-valued face paint through the source material table at the adapter boundary. Preserve unpainted/inherited paint. Host palette slots are transient. Source-local mesh indices, tag tables, texture paths and template fields keep their source meaning. Source renames update inherited labels. A host alias survives a rename, and a deleted key leaves a dormant override that cannot attach by label to a new key. Disambiguate equal display labels by source path. In nested mounts qualify keys by declaring document.

Per-host source visibility overrides are tri-state (inherit, show, hide), shared across placements of that source in the host. A hidden wrapper or ancestor still suppresses its subtree. Source visibility supplies the inherited default. Compute effective state through the nesting chain and apply the outer host's explicit key override to the resulting default, subject to ancestor suppression. Two hosts may render opposite masks. Keep `link_sync_tags` and reset-tag UI as projection operations. Remove the need for `renamed_paint`, mesh retabling and destructive relabeling on the live path.

The host owns wrapper placement, transform, subset, nesting, visibility and aliases. Tools, commands, scripting and inspector setters check the owning document before mutation. A pick may inspect or navigate to a linked element. Editing its geometry, tag definition, material or component opens and activates the source editor, respecting project editable-file rules. Copying out or explicitly packing creates host-owned content. An ordinary live reference save writes only its descriptor and host overrides. **Pack** explicitly freezes the displayed revision into an embedded snapshot owned by the host, ends the subscription, and records the operation in host history. Unpack acquires the external locator again. A packed snapshot has its own identity and works offline.

## 3. From source edit to host frame

1. Publish one `DocDelta {epoch, seq, changed_def_uids, occurrence_paths, keys, kind}` after a successful model transaction, including undo, redo and grouped commands. Adapt `doc/history.rs::DocumentHistory` publish/feed and `resident/updates.rs::InstanceUpdates` classification. Emit stable identities and changes to placement membership, transforms, materials, tags and presets. Classify source editor enter/leave mesh swaps as view state. Interrupted commands publish nothing. Capture immutable changed columns for worker use.
2. Maintain a reverse index from document and definition to mounted occurrences, including nested chains. Enqueue affected views once per frame. Each consumes its own cursor, coalesces changes and applies the latest coherent revision. Hidden tabs can defer work until activation. On a journal gap or generation replacement, reconcile the affected source projection from current state. Preserve unrelated host rows and skip changes outside the selector.
3. Extend `resident/pack.rs::placement_records` with mounted records and `resident/sources.rs` with source-qualified prototype/material lookup. Reuse immutable source columns and compatible source-space bakes. Transform or whole-tag edits update instance rows and visibility flags. For mixed tags use the partial-tag lane's `resident/element_ranges.rs` and render draw ranges for faces, explicit edges and boundaries; keep vertex slots stable. Material changes update palette or affected baked variants. Geometry changes rebake just the touched definitions and dependent variants. Append/tombstone rows in `resident/packed_scene.rs` on add/remove. Update draw, pick and snap masks together.
4. Compose source-local and mount transforms in double precision before subtracting each view origin. For a wide prototype retain the nav-rebake lane's settled-camera background bake. Key a result by source revision, prototype variant and required local bake frame, derived from that occurrence transform and camera. Two far-apart placements may require different frames in one host. Display the previous valid bake during navigation. Drop worker results whose generation, geometry, transform or frame is stale.
5. Map each host pick row to (host ID, ordered mount-wrapper UIDs, source placement path, definition UID, element kind and persistent ID). Keep `stable_uid_of` derivation at each boundary for existing occurrence references. Scope GPU row IDs to one view. Resolve source identity for “open in source”, highlight only the picked occurrence in the host and drop invalid selections on deletion, subset change or reload. Measurements, snap and export resolve the same projected world transform. A host selection never changes the source tab's selection implicitly.

## 4. Save, undo and external writes

Use two distinct signals. The source's content token compared with its saved token drives its own dirty state, including undo to the saved state. A monotonically increasing journal sequence drives presentation. Unsaved source edits have no marker in a host. A source transaction updates the mounted mesh while preserving host cameras and selections. Its title/save prompt tracks its own writable content only. Host save, recovery and project manifest updates serialize live references, including when a linked source is dirty. Recovery of source edits belongs to the source recovery stream.

| Event | Atomic model transition and visible result |
|---|---|
| Source save | Write a revision snapshot. On success record its saved token and resulting file identity/stamp. Later edits stay dirty. The watcher consumes the matching self-write. All mounts retain their live content. Failed writes leave the saved token alone. |
| Host undo/redo | Replay host wrapper, binding or override commands through its `DocumentHistory`. Reacquire on redo. Host history stores locator/spec deltas and never runs a source command. |
| Source undo/redo | Replay source history once. Publish the resulting delta to every host, including restored persistent element IDs. |
| Revert or discard on closing last editor | Load the current disk state into staging; on success replace content under the same entry, clear discarded history, advance epoch and reconcile every mount. Cancel keeps the editor and dirty content. If disk is missing/unreadable retain edits and offer retry or Save As. Closing one of several views of the same editor leaves its edits live. |
| External write, mounted only | Centralize `built_render/src/link_watch.rs` subscriptions by locator. Keep the 1 s scan and 400 ms settling interval. Read once after settling, verify stamp again and publish one replacement. Keep last good data and mark missing/failed until retry. |
| External write with source editor open | Prompt once per entry/version, even for a clean editor. Reload replaces the model as for revert. Keep mine retains memory, acknowledges that external version and marks local content pending save against the new disk baseline. Recheck before writing; prompt again for a newer external version. A write racing the app's save must match its recorded version to count as a self-write. |

`window_document.rs` supplies view/dirty and history actions; `close_documents.rs` must resolve dirty documents once across tabs and windows before releasing leases. Saving a host during multi-document close cannot count as saving its source. `.builtproject` continues to store portable file and placement rows; per-user sessions store tabs/cameras. Runtime IDs, inode data, subscribers and unsaved-source indicators stay in memory.

## 5. Template references

Each entry owns one `LiveTable.presets` store (`ext["built.presets"]`) and compiled template cache. A linked component occurrence resolves its preset, type, role keys and recipe references in its source. Preserve the generated geometry IDs defined in general-base and templates; qualify them by occurrence for picking. A host-created component using a linked template stores `{mount_path: [wrapper_uid, …], preset_uid, type_key}` plus its local values and anchors. Resolve the chain via host descriptors and allow preset metadata lookup even if the subset omits every occurrence of the type. The source owns type edits; the host owns per-copy edits. Source template editor Done emits one revision, Cancel emits none. Invalidate affected host copies by preset UID and effective parameter values; do not insert derived refreshes into host history. A missing mount, preset or type yields an unresolved reference naming the missing target, recoverable on undo or relink. Revalidate the source document identity on relink before binding the same UID. An explicit local duplicate gets a new host preset UID.

## 6. Memory estimate and acceptance measurements

The release fixture in `tests/test_library_huge_perf.py::large_document(survey=True)` builds 3,000 distinct 26 × 26 quad grids, or 2,028,000 grid faces, across sites up to 1,000,000 units apart. The composite-visibility merge (589bf51b2) reports a pack peak of 1.62 GB after streaming, down from 1.98 GB, and hide/show at 7.8/7.5 ms. The navigation merge (4dcf0c0f7) reports p95 9.4 ms. Those are existing single-workload results.

For one extra fully decoded copy, assuming welded grid points, 3 coordinates per point at 4–8 bytes and 4 corners per quad at 4–8 bytes, positions and corner indices alone occupy roughly **59–117 MB** (3,000 × 729 points and 8,112,000 corners, decimal MB). A source tab and two hosts duplicating those columns would avoid roughly **117–235 MB** across the two redundant copies. Deferred, shared or differently encoded columns change that estimate. Additional savings include duplicate placement objects, definition metadata, materials and template stores. Host-specific CPU pack rooms, transformed wide bakes, GPU buffers, visibility masks and pick/snap indexes still cost memory per active view. Release one view without waiting for source eviction.

For the owner's **29.7 GB peak**, let D be the share attributable to fully redundant source-model copies, counted across all copies including the retained one. Two equally covered copies save D/2. For example, if those copies account for 20% of peak, estimated savings are 2.97 GB; if every heavy source is used just once, savings from deduplication approach zero. The fixture does not establish that percentage. Measure unique retained store bytes, process physical footprint, GPU allocations and peak during promotion/reload on the owner's model before predicting an absolute reduction.

Acceptance run: compare baseline and new release with source alone, source plus two hosts, then after closing each consumer. Record per-phase peak/steady bytes, reads per member, unique store pointers, pack count, queued-to-present latency and changed row/range counts. Run cold, warm and partially hydrated cases. Warm mount of an open document must return a traversable mount in **<50 ms**, including subscription and root publication; measure time to first complete draw separately. Index source metadata at load and expand rows on demand. A visible source edit must reach a presented host frame in **<1 display frame + measured incremental update cost**; timestamp commit, queue consumption, changed-data processing and presentation. Report p95 and max at the measured refresh rate. Exercise two transforms, alternating cameras, mixed tags and undo. Require zero full scene packs on ordinary edits, zero file reads on source save, one read per external replacement and the existing navigation and visibility budgets.

### Slice G release replay

Run `scripts/release_check.sh --shared-links RESULTS_DIR` on macOS with release builds of the launcher and both extensions. The directory receives the raw counters and individual frame samples, including samples that miss a budget. The replay ran on an Apple M5 Max with 64 GiB of unified memory, macOS 27.2.1 and a 120 Hz display. Times below are milliseconds. Memory uses decimal GB.

The mixed-tag survey contains 2,028,000 grid faces, 3,000 grid finishes and 200 distinct textures. Its two nested files sit 500,000 and 1,000,000 units from the origin. Both hosts mount the same editor source in the shared run. The independent control copies the survey to two other filesystem identities on the same release. The small nested files retain their original identities in both runs. These are warm-filesystem measurements.

| Model operation | One source identity | Three independent survey identities |
| --- | ---: | ---: |
| First editor open in a fresh process | 277.0 | 279.1 |
| Mount first / second host, including first traversal and cursor installation | 41.17 / 19.24 | 381.50 / 384.50 |
| First complete draw after link action, first / second host | 869.05 / 928.27 | 1187.50 / 1243.53 |
| Survey stores / all geometry member reads / retained survey member bytes | 1 / 3,004 / 121 MB | 3 / 9,008 / 363 MB |
| Release editor / one host / last host, including collection | 36.47 / 24.16 / 59.17 | 64.40 / 82.95 / 40.33 |

The first subset of the equivalent leaf survey hydrated 4 members. Opening its editor promoted the same identity to 3,002 total reads. Its subsequent first and second host mounts took 39.34 / 20.03 ms. The nested-document reader requests full dependency coverage. Reopening after the last lease issued a new document ID.

| Resident model replay | Shared RSS / footprint / lifetime peak | Independent RSS / footprint / lifetime peak |
| --- | ---: | ---: |
| Editor decoded | 0.29 / 0.26 / 0.26 | 0.29 / 0.25 / 0.25 |
| Editor packed | 1.42 / 0.96 / 1.75 | 1.78 / 1.42 / 1.74 |
| First host packed | 2.55 / 2.09 / 2.09 | 2.76 / 2.31 / 2.31 |
| Second host packed | 3.50 / 3.04 / 3.04 | 3.95 / 3.49 / 3.49 |
| Editor closed | 3.51 / 3.05 / 3.05 | 3.94 / 3.48 / 3.49 |
| One host left | 3.51 / 3.05 / 3.05 | 2.03 / 1.18 / 3.49 |
| Last host released | 0.93 / 0.31 / 3.05 | 2.02 / 1.17 / 3.49 |

| Release window | Shared RSS / footprint / lifetime peak / Metal | Independent RSS / footprint / lifetime peak / Metal |
| --- | ---: | ---: |
| Source tab | 3.24 / 4.13 / 4.41 / 0.84 | 3.22 / 3.99 / 4.36 / 0.83 |
| First mounted tab | 4.91 / 4.81 / 4.81 / 1.46 | 5.05 / 4.82 / 4.82 / 1.45 |
| Second mounted tab | 6.72 / 6.62 / 6.63 / 1.46 | 7.04 / 6.84 / 6.84 / 1.46 |
| Editor closed | 6.11 / 6.74 / 7.36 / 0.84 | 6.45 / 6.95 / 7.56 / 0.84 |
| One host left | 6.70 / 7.33 / 7.96 / 0.84 | 7.04 / 7.50 / 8.16 / 0.84 |
| Last host closed | 6.71 / 6.76 / 7.96 / 0.23 | 2.52 / 1.88 / 8.16 / 0.23 |
| Two seconds after last close | 6.71 / 6.66 / 7.96 / 0.23 | 2.51 / 1.82 / 8.16 / 0.23 |

| Shared window with edits and replacement | RSS / footprint / lifetime peak / Metal |
| --- | ---: |
| Second mounted tab | 6.31 / 6.23 / 6.23 / 1.46 |
| After 40 edits and undos | 8.21 / 9.05 / 9.73 / 1.13 |
| Source tab active and edited before save | 11.59 / 11.43 / 11.43 / 2.70 |
| After source self-save | 11.31 / 11.46 / 14.83 / 0.85 |
| Before external replacement, editor tab closed | 12.55 / 12.33 / 14.83 / 2.34 |
| After external replacement | 12.61 / 13.68 / 14.83 / 2.34 |
| Editor reference released | 5.89 / 6.05 / 14.83 / 0.84 |
| One host left | 8.04 / 8.15 / 14.83 / 0.84 |
| Last host closed | 8.02 / 7.55 / 14.83 / 0.23 |
| Two seconds after last close | 8.02 / 7.09 / 14.83 / 0.23 |

Each CPU draw pack retained 576.6 MB of vertices, 82.4 MB of indices and 26.0 MB of material records. The three views retained 1.73 GB of vertex buffers alone. Sharing removed two copies of the 121.0 MB survey member store. Metal allocations are a separate device counter and can contribute to the physical footprint. The two matched windows only opened and closed tabs. The third window also exercised both host cameras, source self-save and external replacement. Peaks retain earlier high-water marks. A positive final footprint includes the live application and its retained allocations. These counters do not identify their individual owners.

The owner's reported 29.7 GB peak exceeds this synthetic replay. Source reuse, placement topology, simultaneous views and transient allocations in that session are unknown. This run measures the savings for its own three-consumer topology only.

| Edit to host draw submission, 40 edits and undos across alternating host cameras | p95 | Max |
| --- | ---: | ---: |
| Commit return to cursor consumption | 0.15 | 0.20 |
| Projection | 0.14 | 0.15 |
| Resident update | 2.07 | 6.30 |
| Commit return to host submission | 42.63 | 45.17 |

At 120 Hz the allowance was 8.33 ms plus that frame's projection and update. 40 of 40 frames missed it. Timing ends when the renderer submits the host frame. The model replay changed one prototype and one resident row per host per edit, with zero visibility-range changes. The window recorded zero full packs on edits and zero host geometry work on source self-save through watcher settling. A single external replacement read 3,002 distinct survey members once apiece and reached both hosts.

In a main-thread sample of the selected-wrapper edit, 412 samples ran through `selection_box_segments` and 362 of those gathered descendant placement points in `compute_obb`. The selection outline recomputes an exact oriented box after the edit, including unrelated grid definitions. An incremental fix needs retained per-definition extents in the selection frame and invalidation on transformed, removed or replaced occurrences. Reusing the old box can clip a growing link. The release assertion continues to expose this miss.

The edited window reached 11.43 GB before saving and 14.83 GB during self-save. Replacing the disk file and refreshing both hosts left that high-water mark unchanged. Two seconds after the last close, Metal held 0.23 GB and the process footprint was 7.09 GB. In the matched unedited runs, the shared process retained 6.66 GB versus 1.82 GB for the independent control at the same point. Reopening obtained a fresh document identity in the model replay. The owner of the excess post-close window memory remains unidentified.

A separate control cleared the selection in each host before editing. All 40 edits and undos reached host submission within the allowance, with an 8.36 ms p95 and a 10.02 ms maximum.

The warm-mount profile put 218 main-thread samples in `MountLayout::prepare`, including 214 in the per-mesh projection closure. On the first host, the projection builds a namespaced layout and the cursor installation indexes its placements. The second host reuses the layout. The subscription change avoids redundant definition lookups. Two runs alongside compilation and the full four-worker suite recorded first warm mounts of 49.85 and 60.60 ms. The 50 ms gate applies to every measured warm mount.

| Existing release checks | Measured | Budget |
| --- | ---: | ---: |
| Survey navigation, p95 / max | 7.41 / 12.80 | 33 / 100 |
| Linked survey hide / show | 12.71 / 10.29 | 50 each |
| 10,000 mixed prototypes, first hide | 77.83 | 50 |
| Painted line / erase / move / push | 50.3 / 57.2 / 59.0 / 127.2 | 90 / 90 / 90 / 180 |
| Painted far from the origin line / erase / move / push | 74.4 / 59.3 / 64.0 / 123.9 | 90 / 90 / 90 / 180 |
| Live recipe commit, median of nine | 0.930 | Exactly 10 of 1,000 recipes changed |

The separate 10,000-prototype tag test exceeded 50 ms on the first hide in the release batch. Its standalone rerun took 6.32 ms to hide and 4.05 ms to show. In a profiling run of 220 toggles, two exceeded 50 ms, with 11.75 ms p95 and 72.61 ms maximum. Of 575 main-thread samples, 257 ran through `PackedScene::filter_draws`, including 98 joining the parallel draw preparation in `tag_draws::apply`. The profile covers repeated toggles and cannot assign the entire first-hide delay to those joins. The resident pack stayed intact.

### Shared-link performance follow-up

Each ownership case opens an editor and two hosts in a fresh process. Each host in the independent process references a different copy of the same synthetic survey. The edited replay alternates 40 edits and undos between views with the link selected. Latency ends when the host submits its frame. Memory uses decimal GB from Darwin process counters.

| Operation | Baseline | Follow-up | Main-thread samples before → after |
| --- | ---: | ---: | --- |
| Two seconds after the last close, shared / independent RSS | 6.73 / 2.53 GB | 2.11 / 2.35 GB | Garbage collection (63 samples) → start-page render (87), document reclaim (16) |
| Two seconds after the last close, shared / independent physical footprint | 6.60 / 1.90 GB | 0.90 / 1.04 GB | Empty allocator regions accounted for most of the excess resident memory |
| Edited save, footprint high-water mark | 15.12 GB | 6.24 GB | Thumbnail capture (426 samples), whole-scene pack (275) → snapshot traversal (342), group writing (321) |
| Selected link, edit-to-submission p95 | 37.51 ms | 7.96 ms | Full `compute_obb` traversal (98 samples) → renderer (31), zero full outline traversals |
| 10,000 mixed prototypes, first hide / show | 77.83 ms first hide in the slice G release batch | 10.36 / 7.44 ms | `filter_draws` (257 samples), including worker joins (98) → filter (383), including native tag draw updates (136), zero joins |

**Last close.** A retired view kept its units cache, which held the history and its source scene. The shared baseline retained 3,002 deferred meshes even though the document registry had released its leases. Clearing the document-owned view caches removed that reference. A VM map also showed about 4.2 GiB of empty large allocations and 0.85 GiB of empty small allocations. Explicit allocator pressure relief returned zero. The macOS launcher now starts with the space-efficient allocator configuration when the caller has supplied no setting. The release gate checks weak references to all three scenes and allows 256 MiB of process-to-process variation in both settled RSS and footprint.

**Save.** The baseline rose from 11.72 to 15.12 GB during the thumbnail render. Snapshot preparation, backup and archive writing all ran below that peak. A geometry edit on a wide prototype used to invalidate the whole resident pack. The preview now rebakes the changed prototype in its original f64 placement frame. Moving or removing a wide placement still refreshes the pack. The test also checks the saved PNG signature and that capture reused the editor pack. The matrix measured a 5.55 GB footprint immediately before save and the existing 6.24 GB process high-water mark held through the save. A repeat held its 6.26 GB peak. The test allows a new high-water mark of up to 115% of the pre-save footprint and accounts for any earlier process peak.

**Selection.** A mounted link with explicit axes retains the world transform and projected extents of each placement. A contiguous mesh-only receipt remeasures the changed placement and reduces the extents, so shrinking geometry can move an extreme inward. A missed receipt or placement change rebuilds the outline. Links with an inferred orientation use the existing full measurement because an edit can change the best-fitting axes. Host rows, tab counts and inspector records are reused only while their inputs remain valid. A separate rotated-link test compares all eight corners against a full recomputation across an edit and undo. The staging bake skips the host-wide duplicate-UID lookup because each staging row feeds an existing prototype slot. The renderer acquires the drawable during the mounted update, writes the changed draw commands and bounds, and reuses GPU bindings while their buffers remain valid. Changing one prototype's material updates only its textured draw range. The final release matrix measured 7.96 ms p95 and 8.58 ms maximum. A second process measured 4.56 ms p95 and 9.24 ms maximum. One of 40 frames in each process exceeded 8.33 ms. Intermediate builds reached 9.81–16.78 ms p95 before the full-host scan was removed. These timings end at host submission. Physical scanout was unavailable.

**Tags.** Small tagged prototypes now retain their triangle incidence at install. Visibility changes update only affected draws, combine nearby writes and avoid spawning and joining workers for each toggle. A filter change also cancels a stale snap-index read at its next prototype boundary. In a separate first-hide diagnostic, leaving the initial reader active yielded 14–54 ms across four processes. With that reader disabled for diagnosis, the same first hides took 7–8 ms. The local pre-change standalone hide/show took 11.90/14.27 ms. The release test keeps the reader enabled and checks three hide/show cycles against 50 ms each. A separate 280-toggle run measured 4.93 ms p95 and 9.43 ms maximum. With the sampling profiler attached, another 280 toggles measured 6.26 ms p95 and one 83.29 ms outlier. An earlier profiled run also had a 140.25 ms outlier. Both unsampled stress runs stayed below 50 ms.

**Interaction checks.** In a 900 × 650 window seeded with 17 missing recent paths, the replay opened both hosts and the source, selected each host link, erased a source edge, switched hosts through tab overflow, orbited, undid and redid the edit, saved, then closed the source and both hosts. Undo restored the fourth edge and the face. The first walkthrough had opened the hosts without selecting their links. The corrected input explicitly selects each link and checks both selections after the edit. The first dense tag fixture made the face change hard to see at fit-to-window scale. Separating the tagged and untagged regions and tagging the corresponding edges made two complete hide/show cycles visible in the captured frames.

The companion release checks measured 6.04 ms p95 survey navigation, 13.89/9.56 ms linked hide/show and a 0.928 ms median live-recipe commit affecting exactly 10 of 1,000 recipes. The painted model's line/erase/move/push checks took 52.7/60.9/60.2/129.9 ms locally and 79.6/64.0/65.3/128.3 ms far from the origin. Full-coverage warm mounts took 40.29/20.47 ms and partial-source promotion took 37.50/18.98 ms for the two hosts. A second full-coverage run took 39.77/19.57 ms. One earlier full-coverage process measured 50.97 ms on its first mount against the 50 ms limit. The first four-worker run of the final code measured a 98.2 ms painted line edit and a 51.9 ms selection-panel frame. The isolated confirmation measured 54.4 and 34.2 ms against limits of 90 and 50 ms. The repeated four-worker suite finished with 15,294 passes, 47 skips and two expected failures. Its existing load check skipped the assembly control after a 232.0 ms push and a 55.5 ms panel frame. Both passed in isolation at 110.8 and 34.0 ms. All 34 dedicated release checks passed.

**CPU draw packs.** Each of the editor and two hosts held 576,577,148 vertex bytes, 82,368,164 index bytes and 26,006,448 material bytes. The instance table occupied 240,240 bytes per pack and the main indirect command table occupied 60,060 bytes. SHA-256 over each entire initial vertex stream and separately over its 3,003 prototype blocks matched across all three packs, including the host translated by 500 km. Together those vertex streams account for 1.730 GB. The renderer separately retains CPU index, expanded edge, material and command data for updates. Its compact face vertex buffer lives on the GPU.

- CPU picking uses vertex positions and indices. Snapping reads positions and tag-filtered triangle indices. Edge generation for tag changes also reads vertex positions. An index alone cannot locate a hit in model space.
- Each 28-byte vertex carries 12 bytes of position, 12 bytes of normal and 4 bytes of colour. Dropping the latter two fields could save 329.5 MB per pack if re-upload and rebaking can reconstruct them. Tab resume currently uploads the interleaved buffer, and geometry replacement can append to or rewrite the resident arrays.
- Sharing one immutable initial vertex stream across these three views could save **1,153,154,296 bytes** on this replay. A shared implementation must detach changed geometry, paint variants and view-specific precision bakes. Each host needs its own visibility and index ordering, placement rows, picking identities and edit state. The follow-up leaves the CPU vertex streams allocated.

### Shared CPU draw blocks

The document registry indexes immutable vertex and index extents by their baked bytes. A resident pack gets a contiguous copy-on-write mapping with its own draw commands, placement rows, material records, pick identities and edit room. The mounted picking address supplies the source lease and local definition, including for nested projections. A paint or precision variant shares only extents that match byte for byte.

Large prototypes retain their page offset across views so a subset or an unrelated host prefix can reuse their interiors. Small prototypes stay densely packed. Boundary pages share when their adjacent bytes and source match. Writing a boundary can copy one page containing parts of two prototypes. Growing the append room preserves the shared backing and carries forward any private changes. When the last view releases a variant, the registry's weak index lets its backing go.

On macOS the arrays use anonymous Mach mappings. Reading an alias charges resident pages to that address range even when the underlying storage is shared. On renderer handoff, the inactive tab remaps its own memory object at the same address. This releases its address translations and preserves private edits and outstanding NumPy references. The Windows implementation uses private views of pagefile sections. Other Unix systems use private views of an unlinked temporary file. The platform mapping code was exercised on macOS and cross-compiled for Windows and Linux.

The release matrix used a synthetic two-million-face survey. Each row gives process RSS, current physical footprint and the process footprint high-water mark, in that order, in decimal GB. Each ownership case ran in a fresh process. The edited window saved the source and processed an external replacement before closing.

| Process and phase | Before, RSS / footprint / peak (GB) | Shared blocks, RSS / footprint / peak (GB) |
| --- | ---: | ---: |
| Shared model, source only | 1.42 / 0.97 / 1.75 | 1.52 / 1.07 / 1.74 |
| Shared model, first host | 2.56 / 2.11 / 2.11 | 2.01 / 1.56 / 1.74 |
| Shared model, second host | 3.51 / 3.06 / 3.06 | 2.36 / 1.91 / 1.91 |
| Partial source promoted, second host | 3.53 / 3.07 / 3.07 | 2.38 / 1.92 / 1.92 |
| Independent sources, second host | 3.93 / 3.48 / 3.48 | 2.99 / 2.44 / 2.44 |
| Edited window, second host active | 5.29 / 4.68 / 4.84 | 4.39 / 3.71 / 3.97 |
| Edited window, save complete | 4.53 / 4.77 / 6.30 | 3.32 / 3.51 / 4.98 |
| Edited window, two seconds after last close | 2.17 / 0.62 / 6.55 | 2.22 / 0.60 / 5.97 |
| Unedited shared window, two seconds after last close | 2.11 / 0.63 / 5.69 | 2.11 / 0.98 / 4.66 |
| Independent window, second host active | 5.58 / 4.77 / 4.95 | 4.79 / 4.02 / 4.17 |
| Independent window, two seconds after last close | 2.35 / 1.04 / 5.83 | 2.29 / 0.96 / 5.05 |

All 3,003 prototype vertex blocks and the complete 576,577,148-byte vertex stream matched the original bake in both hosts, including the host translated by 500 km. Each host reused 659,043,616 bytes of vertex and index backing including reserve. The release gates require at least 95% reuse on the shared source, compare actual footprint growth as hosts open, and bound live-window RSS growth after GPU upload. Separate files with identical geometry use different registry entries. The independent window gate allows under 1% cross-pack reuse for its common nested sources. Identical extents within one pack can also share backing. After the last close, all tracked scenes had been released. In the unedited shared run the settled footprint rose from 0.63 to 0.98 GB, within 0.02 GB of the independent control and inside the 256 MiB budget.

Each view still bakes the cold draw stream before it resolves matching extents. Cold CPU packing for the source and two hosts took 0.38 / 0.42 / 0.38 s before sharing and 0.43 / 0.45 / 0.42 s with sharing. Time to first draw for the two hosts changed from 1.48 / 1.67 s to 1.10 / 1.24 s. Hashing large extents uses the existing geometry worker pool. Warm shared mounts took 41.12 / 19.95 ms and partial-source promotion took 40.42 / 19.11 ms.

Across 40 selected-host edits and undos, edit-to-submission latency was 4.94 ms p95 and 8.21 ms maximum, with an 8.33 ms p95 budget. Navigation took 5.01 ms p95. Linked hide/show took 11.56 / 10.57 ms. Three hide/show cycles across 10,000 mixed prototypes ranged from 3.89 to 9.08 ms. Painted line, erase, move and push took 53.4 / 59.0 / 60.6 / 131.6 ms near the origin and 76.3 / 60.5 / 63.1 / 127.6 ms far away. The median live-recipe commit took 0.899 ms for 10 dirty rows of 1,000.

**Normals and colours.** An upload experiment retained the positions and one RGBA per triangle. It reconstructed flat normals from the triangle positions, used the edge defaults and allowed exact per-corner exceptions. All 20,592,041 interleaved vertices matched the survey bake byte for byte. Its 329.47 MB of normal and colour fields needed 16.22 MB of triangle colours and zero exceptional normals. Across seven warmed CPU staging passes, the median was 18.67 ms to reconstruct the full upload and 9.17 ms to copy the existing vertices. For a changed span of 4,056 face vertices the corresponding medians were 3.83 and 1.38 microseconds. These timings exclude GPU submission. Smooth and authored corner normals need their original attributes or exceptions, and face colours need paint information. The shipped path keeps the interleaved attributes in the shared blocks.

**Hands-on replay.** In a 900 × 650 window with 20 recent entries, including 17 missing files, the walkthrough opened both hosts and the source through Recents, selected each host link, erased a source edge, switched hosts through tab overflow, hid and showed the link, orbited, undid and redid the edit, saved, then closed the source and both hosts. A second fixture exercised two mixed-tag hide/show cycles. The replay verified both host selections, the restored edge and face, the clean save, pixel restoration and the final Start page. All steps completed with real menu, key and pointer input. The 24 cropped application frames and raw measurement JSON are in the worktree's `frames-shared-packs/` directory.

The final release matrix passed all 36 checks. The four-worker suite recorded 15,305 passes, 46 skips, two expected failures and two failures. The painted far-origin line commit took 93.7 ms under four workers, 76.3 ms in the release matrix and 78.4 ms on its isolated rerun, against the 90 ms budget. The native window-buttons test reproduced its fullscreen failure in isolation with the macOS session locked. The native menu test passed. Across the Rust crates, 824 release tests passed and four were ignored.

## 7. Implementation slices

Sizes describe implementation and integration effort. A defines the entry/lease interface, B the mount-record contract and D the delta contract. Agree those interfaces first. Each row owns its files and a separate test module; consumers can develop against fixture implementations while prerequisites land.

| Slice | Size / depends on | File ownership and change | Archive format | Acceptance test |
|---|---|---|---|---|
| A. Entry and coverage | L / first | New core `document_registry.rs`, `file_links.rs`, `model/link_meshes.rs`. Acquire/release, indexed loading, promotion and identity. | None | Concurrent alias open, atomic replace, hard-link split, failed promotion and last lease release. |
| B. Mount projections | L / A | `model/{links,link_io,links_api}.rs`, `link_subset.rs`, `link_tree*`, `link_scan.rs`. Resolve wrappers, namespace overrides, selectors, pack/unpack, descriptor serialization. | .built keyed bindings and overrides; packed snapshots retain embedded payload | Diamond, cycle, missing source, no-links save, opposite visibility, palette collision, selected child transform, host subset undo after source edit. |
| C. Editor and disk lifecycle | M / A, B | Render `window_document.rs`, `close_documents.rs`, `linked_files.rs`, `link_watch.rs` and tab/open/save adapters. Connect existing project/session persistence. | None | Dirty source and clean host, close in either order, self-save, external reload/keep, discard failure and Save As. |
| D. Source journal | M / A | Core `doc/history.rs`, `doc/history/`, new `mount_changes.rs`. Publish qualified IDs, coalesce and recover cursor gaps. | None | Undo/redo, rollback, nested fan-out, late subscriber, missed delta and stale reload epoch. |
| E. Resident views and picking | L / B, D | Core `resident/{pack,sources,packed_scene,updates,element_ranges}.rs`, inference, render draw ranges and view upload. Integrate partial-tag implementation before editing its files. | None | One changed prototype in two hosts, edge/face ranges, same source picked twice, far-origin camera races and background view resume. |
| F. Linked templates | M / B, D | Core `live/{presets,template}.rs`, template session and component resolver. Persist qualified refs and invalidate dependent host copies. | .built external preset reference with expected source document UID | Type rename, source Done/Cancel, per-copy undo, subset with no instances, missing mount and duplicate locally. |
| G. Release measurements | M / A–F integration | `tests/test_library_huge_perf.py` and release runner instrumentation. | None | §6 matrix, first/last mount lifetime and no work on self-save. |

Slice A exposes the lease as `scene._document_lease` on a successfully opened document and as `link_definition(group)[0]._document_lease` on a mounted definition. Both provide `document_id` (the runtime identity), `source` (the shared indexed disk model for this revision), and `member_count` (published geometry coverage). `source.descriptor()` returns a private copy of the file metadata for a projection. `source.member(name)` returns immutable shared geometry bytes or None for a member outside current coverage. Hold the lease while following the locator. Hold the source object to pin a specific revision during asynchronous work. Releasing the last reference retires each object. The disk model is the upstream input to the editor and to host-specific projections. Tab lifecycle, source transactions and resident rendering attach in C, D and E.

Slice B writes Built format 4. The wrapper's `ext.link` holds its locator, selector and nesting policy. The archive's `scene.link_mounts` table carries per-source settings. Its `visibility` map uses source tag keys, `folder_overrides` uses source folder keys and `material_bindings` uses persistent source material UIDs. The tag and folder bindings retain host UIDs under source keys. A live mount reacquires inherited styles from the source. Styles also used by host geometry remain available offline. Each material binding names its host palette entry and UID. The optional `alias` flag preserves a host rename. Unpacked placement trees are regenerated when the source is available. Pack stores the displayed geometry and the paint recipes it needs. F adds its reference fields to this envelope. No older-build compatibility requirement. The .builtproject manifest and session schema need no change. Design baseline is 7277921fd; the partial-tag implementation inspected at 3f21527c6 is on its performance branch and must be integrated with E.

Slice D exposes `built_core.DocumentHistory.mount_changes(wrapper)`. It returns an independent cursor for each source occurrence in the mounted projection, including nested sources. A packed or unresolved wrapper returns an empty list. Acquire cursors when installing the projection and discard them when replacing, packing or removing it.

Poll each cursor once per host frame. An idle cursor returns `None`. A batch carries the wrapper UID chain in `mount_path`, the runtime `document_id`, generation `epoch`, source sequence `seq`, a `reload` flag and deduplicated `changes`. Each change is a triple of domain, qualifier and source-local key. Geometry uses the definition UID as qualifier for persistent vertex, edge and face IDs. Definition, placement, material, tag and scene keys have an empty qualifier. Record keys use their family, including `presets` and `material_uids`. A consumer resolves the touched keys against the latest source state.

The first poll, an incomplete transaction record, a gap beyond the retained 256 transactions or a replacement generation requests a reload. Install the current source snapshot only if `cursor.accept_reload(epoch, seq)` succeeds. A newer edit or replacement invalidates the pending snapshot. Poll again to recover. Incremental polls advance that cursor alone. Source history owns the sequence across execute, undo and redo. An interrupted command that restores its original state publishes nothing.

## 8. Questions for the owner

- Which activity in the 29.7 GB session should we replay, and which files were open or placed more than once at its peak?
- When a linked source has unsaved edits, where do you need to see that status while working in a composite?
- After opening a picked linked element for editing, what selection and camera context would you like when you return to its host?
- When a referenced template disappears or changes type, what information would help you repair the host occurrence?
