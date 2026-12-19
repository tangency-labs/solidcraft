# Craft bridge, revision 2: a Manufacture workspace for SolidCraft (CAM)

| | |
|---|---|
| Status | Draft, open for comment |
| Proposer | BT-USA |
| Revises | `docs/rfcs/0001-craft-bridge.md` (Draft, 2026-11-07), for CAM only |
| Builds on | RFC 0002 (plugins), RFC 0015 (plugin panels, workspaces and viewport content), RFC 0023 (manufacturing intent and setups, #24834) |
| Repositories | tangency-labs/solidcraft (host), NeoTech/Camcraft and other `craft:plugin` CAM consumers |
| Read against | solidcraft `main` at `89a44fe` (2026-11-28) and `79fe261` (2026-12-14); Camcraft `main` at `740b441` (2026-11-28) |

Nothing here is built. Every behaviour below is described from first principles and from public standards and papers listed in section 9. All example geometry is invented: blocks, pockets and holes with round numbers.

---

## 1. Summary and motivation

**The ask.** Let a person (or an agent) design a part in SolidCraft, switch the workspace dropdown from Design to Manufacture, and program CAM directly on that live design with no export and no import. When the design changes, SolidCraft says at once which setups and operations the change touched, says why, and lets the user regenerate them with one command that runs in the background. Nothing is ever guessed: a reference that is lost, merged or split in a way that changes its meaning stops its operation with "needs attention" and an explanation.

**Out of scope.** 3D-printing build preparation, slicing, nesting, support generation and distortion compensation are not part of this RFC. Printing stays with external slicers through Send to App (RFC 0018). Any future change-tracked hand-off to a slicer or additive build preparation belongs in a separate RFC.

**Who owns what** (fixed by this proposal, not open for debate in it):

| Piece | Owner | Depends on |
|---|---|---|
| Manufacture workspace shell (with panels keyed by a setup's process kind), setups and their process settings (from RFC 0023, #24834), change-set events, persistent geometry references, staleness detection, background-regenerate framework, plugin seam, save-format hooks, API versioning, manufacturing variants, process plans and releases | **SolidCraft** | nothing below |
| Stock, tools, operations, toolpaths, simulation, post-processing within a setup | **CamCraft** (and other `craft:plugin` CAM plugins) | SolidCraft's public host API only |

The dependency arrow points one way. SolidCraft never depends on CamCraft or any other CAM plugin. Plugins plug into the same seam and appear under the **Manufacture** workspace.

**Why now.** Each piece already exists in part, and this RFC is mostly about joining them correctly:

- SolidCraft names every face from exact kernel history (`F2:top`, split pieces told apart by their neighbours, merges recorded as aliases) and already matches linked-design faces by those names with explicit outcomes.
- RFC 0002 and RFC 0015 already decided that a full manufacturing workflow may ship as a plugin, with host-drawn panels, a plugin workspace, per-design plugin data in the `.sc` container, long jobs and file-format slots. The `craft-plugin` and `craft-plugin-wasm` crates already run sandboxed WebAssembly components with transactions, panel data, storage and `design.changed` listeners.
- CamCraft already derives an operation's state from a digest of its inputs taken at generation time (no stored "stale" flag), already reads SolidCraft's model cache, and already follows picks by SolidCraft face names when the names leave no doubt.

What is missing is the part that makes the joined system trustworthy: an **exact, cheap, never-missing** answer to "which operations did this edit affect?", owned by the host so that every CAM plugin gets the same answer.

**The one critical failure.** A path that is shown as up to date when it is not can put a cutter through a fixture, a clamp or a hand. The design below therefore makes staleness a property the host *computes* from what each generator actually read, inside a deterministic sandbox where nothing else can be read. It is never a flag that someone has to remember to set.

**One chain from design to finished part.** One base model in one design can be carried across several CAM setups: roughing and drilling in a vise, wire EDM cut-off, and finishing in a fixture, each step taking as its stock the exact in-process body the step before it left (section 2.4). Every link in that chain (design revision, manufacturing variant, setups, operations, in-process bodies, posted programs) is versioned together. An edit anywhere upstream marks exactly the downstream links it affects, and every posted program says which design revision and which stamp produced it (section 5.2).

**What changes in RFC 0001.** RFC 0001 proposed two separate apps linked by an exchange file. This revision keeps that file (`.craftx`) as the path for standalone use, and makes the in-app path primary for CAM: CAM plugins run inside SolidCraft as `craft:plugin` workbench components against the live design. RFC 0001's PCBCraft parts are unchanged.

---

## 2. User experience

### 2.1 The workspace dropdown

The switcher that today offers Design, Drawing and Render gains one entry, **Manufacture**. It is a host workspace (`ui.workspace {"workspace": "manufacture"}`), not a `plugin:` workspace, because the host draws its shell. Inside it, a process selector picks among installed CAM plugins:

```
Design ▾
  Design
  Drawing
  Render
  Manufacture
```

**Setups (RFC 0023).** Setups are host data from RFC 0023 (#24834): each is a process with its settings, holds manufacturing intent attached to faces (print bridges, insert bores, hole fits), and applies it on an export copy, never changing the model. RFC 0023's setups panel (the setups list, process settings and export from a setup) registers into this shell keyed by the setup's process kind, alongside CAM plugin panels. Until the shell lands, RFC 0023's setup tools stay in the Design workspace. CAM plugins read a setup and add their own panels to it; a process plan refers to a setup by its id, and this RFC asks RFC 0023 for an id that stays the same when the setup is renamed.

If no CAM plugin is installed, Manufacture still opens and shows one line: which plugins provide processes, and that nothing is downloaded or run without the user's approval (RFC 0002 rules unchanged).

The host draws: the switcher entry, the process selector, the **Manufacture browser** (one tree: manufacturing variants, then setups, then operations), the status column in that tree, the regenerate commands, the needs-attention banner and the job rows in the existing operations panel. Plugins draw nothing themselves. They declare panels (operation forms, tool library), ribbon tabs and viewport overlay layers through RFC 0015 interfaces, and each of their panels carries the plugin badge RFC 0015 requires.

**Host UI capabilities needed by real CAM plugins.** Experience from third-party CAM plugins on today's plugin API shows a clear set of UI gaps: drawing toolpaths and dashed rapid moves in the 3D viewport (#19617, #20039), refreshing a panel when the active design or tab changes (covered here by `change-set@0.1` plus an active-design event on the panel lifecycle), dynamic dropdown choices populated at runtime (#23373), and selection-gated panel toolbar buttons (#27001). Those UI primitives belong on the RFC 0015 plugin-UI layer and benefit every CAM plugin that targets the Manufacture workspace; explicit `manufacture.regenerate` commands also remove the need for form-OK workarounds to trigger recomputation.

### 2.2 Status of every item, and why

Every derived item (an operation, a toolpath, a post output) has one status, computed by the host and never stored:

| Status | Shown as (theme roles, plus a word, never colour alone) | Meaning | What the user can do |
|---|---|---|---|
| Up to date | `ok` dot, "Up to date" | Every input this item's generator read is unchanged, and every upstream producer it read is also up to date | Post, export, simulate |
| Stale | `warn` dot, "Stale" | At least one input it read (or an upstream producer it depends on) has changed; the old result is still shown, drawn dimmed | Regenerate |
| Needs attention | `error` triangle, "Needs attention" | A reference it depends on is missing, merged, split in a way that changes its meaning, or only found by geometry | Re-pick or edit; regenerate is refused until then |
| Regenerating | progress ring, "Regenerating 40%" | A background job is running | Cancel |
| Failed | `error` dot, "Failed" | The generator refused (for example a tool that cannot reach a floor); its message is shown | Edit the item |
| Never generated | hollow dot | No result yet | Regenerate |

Status rolls up: a setup shows the worst status of its items, with a count ("3 stale, 1 needs attention").

**The reason is always shown.** Hovering or selecting a stale item shows the reason list, computed from the same data that decided the status:

```
Pocket 1 — Stale
  • Face "F2:top" changed inside this operation's region
      after "Hole 3" was edited (diameter 6 → 8 mm)
  • Parameter "wall" changed 3 → 3.5 mm (read by: finish allowance)
```

A needs-attention item shows a banner at the top of its form and in the browser:

```
Contour 2 — Needs attention
  The face picked as "Wall A" (F4:side:l2) was split into 2 pieces by "Slot 1".
  This operation needs one face. Re-pick the wall, or change the pick to "all pieces".
  [Show the pieces]  [Re-pick]
```

The old toolpath stays visible (dimmed, hatched), is never posted, and is never silently retargeted.

### 2.3 Regenerate commands

Regeneration is always explicit and always runs off the window thread.

| Command | Does | Returns at once |
|---|---|---|
| `manufacture.regenerate {items: [id]}` | Regenerates the named items (and any stale upstream producers they require, in topological order) | `{jobs: [{item, job}], refused: [{item, reason}]}` |
| `manufacture.regenerate {setup: id}` | Every stale or never-generated item in one setup | same |
| `manufacture.regenerate {scope: "stale"}` | Every stale item in the design | same |
| `manufacture.status {items?}` | Status and reasons, as data | `{items: [{id, status, reasons, job?}]}` |
| `manufacture.wait {jobs, timeout_ms}` | For scripts and agents: waits for jobs | `{done, pending}` |
| `manufacture.cancel {jobs}` | Cancels; nothing is adopted | `{cancelled}` |
| `ref.repick {item, slot, refs}` | Replaces one reference slot; one undo step | `{status}` |
| `manufacture.release {name, items}` | Records an immutable release: design revision plus every item's stamp; one undo step | `{release, items}` |
| `plan.add_step {kind, after, input}` / `plan.move_step` / `plan.set_input` | Edits the process plan (which step takes which earlier step's body); one undo step each | `{plan}` |
| `manufacture.trace {stamp}` | Which item, revision and releases a stamp (from an output file) belongs to | `{item, revision, releases}` |

All have input and output schemas. Programmatic calls never open dialogs: an item that needs attention is refused with a reason, not prompted. The ribbon shows the same three regenerate buttons (this item, this setup, all stale); the browser's context menu has them too. Keyboard shortcuts follow SolidCraft's shared-controls rules and are left to the maintainers.

### 2.4 One environment, one base model: multi-setup CAM, EDM and finishing

One design file holds one **base model**. Every manufacturing step works on that model, or on an in-process body derived from it inside the same design, and every step is linked to the steps before it. There is no export between setups and no second copy of the part anywhere.

**The steps, in one design:**

| # | Step | Workspace | Works on | Produces (published to the next step) |
|---|---|---|---|---|
| 1 | Design the part | Design | the base model | base body, face names |
| 2 | Shop variant: machining allowance on finished faces, holes filled for drilling later, raw stock and carrier tab | Manufacture › Variants | base body | variant body (exact) |
| 3 | Setup 1 (CNC roughing & drilling in vise) | Manufacture › CAM | variant body and raw stock | toolpaths, posts, **in-process body 1** |
| 4 | Manual step marker: inspect, flip, stress relief | Manufacture › Plan | (none) | a recorded step with its own status and notes; no geometry |
| 5 | Setup 2 (Wire EDM cut-off of carrier tab) | Manufacture › CAM | in-process body 1 | EDM program, **in-process body 2** (with cut-off stub) |
| 6 | Setup 3 (CNC finishing in fixture: remove stub, finish datums, final features) | Manufacture › CAM | in-process body 2 as stock, fixture bodies from the variant | toolpaths, posts, **finished in-process body** |
| 7 | Compare finished in-process body with the base model | Manufacture › Plan | finished body and base body | remaining stock per face; anything not removed is flagged |

Steps can be reordered or repeated (several CNC setups, wire or sinker EDM at any point), because each step only reads the body the previous step published.

**What links them.** Each step's footprint records the regions it read of the body it was given and the upstream item stamp it depended on (section 3.3). Each step publishes its result body through the host (section 3.5). So a design edit flows down the chain exactly as far as it really reaches:

```
Base model "Bracket"  rev 41
└─ Variant "Shop stock + 0.5"                           Up to date
   └─ Setup 1 "Vise rough + drill" (CNC)                Stale  ← bore Ø8 → Ø8.5 in Design
      ├─ Face mill top                                  Up to date
      └─ Bore drill                                     Stale  ← face "F6:bore" changed
         └─ In-process body 1                           Stale  ← upstream "Bore drill" stale
            └─ Setup 2 "Wire EDM cut-off"               Up to date (its region is the carrier tab)
               └─ In-process body 2
                  └─ Setup 3 "Fixture finish" (CNC)     Up to date
Plan check: remaining stock                             Stale  ← upstream "Bore drill" stale
Release "R3"  rev 39                                    Outdated by 2 items
```

The user can move between Design and Manufacture at any time; both show the same revision of the same base model. A design edit made from Manufacture is an ordinary design edit.

**The plan.** The ordered list of steps is a host object, the **process plan**: steps, their order, which body each step takes from which earlier step, and manual-step markers. It is design data (one format file, `manufacture/plan.json`), editable as commands (`plan.add_step`, `plan.move_step`, `plan.set_input`), shown as the top level of the Manufacture browser, and versioned with the design. Releases (section 5.2) snapshot the whole plan and are stored in the same file.

### 2.5 Editing the design while in Manufacture

Design edits are allowed from any workspace. After every committed edit, undo or redo, the status column updates in the same frame the model does. Undo restores "Up to date" with no regeneration when the earlier result is still in the result cache (section 3.4).

---

## 3. Host API (owned by SolidCraft)

The host API is six pieces. All of them are additions: nothing existing changes meaning.

### 3.1 Persistent references

A **reference** is how a plugin names geometry. It is SolidCraft's own data, never a kernel type:

```
GeoRef {
  body:   BodyKey,              // component path + body name; renames are remapped by the host
  kind:   face | edge | vertex | sketch_curve | construction,
  name:   String,               // SolidCraft's history name, e.g. "F2:top", "F4:side:l4"
  arity:  one | pieces,         // does the operation need exactly one entity, or accept all pieces of it?
  pin:    Digest,               // the entity's surface/geometry digest when picked (section 3.3)
}
```

`ref.resolve {refs}` returns one outcome per reference. The outcomes reuse the vocabulary SolidCraft already uses for linked designs, with one rule added: anything that is not certain stops the item.

| Outcome | Host's meaning | Item status |
|---|---|---|
| `exact` | The name, or a synonym of it (one face built from several roles), names exactly one entity | normal |
| `pieces` | Several pieces carry the name (a cut split the face) | `arity: pieces` → normal, using all pieces; `arity: one` → **needs attention** |
| `merged` | The name now survives only as an alias of a merged face | **needs attention**: the entity is not the one picked |
| `unverified` | Found only by geometry (`verified: false` in the naming record) | **needs attention**: "check this" |
| `missing` | Nothing answers to the name | **needs attention**, naming the face and the feature that last owned it |

The host never retargets a reference. Only `ref.repick` changes one, and it is one undo step.

Body renames and component moves go through the host's existing reference remapping (the same walk that renames body references in features), so plugin references follow them.

### 3.2 Change-set events

After every committed change to the document (an edit, undo, redo, a parameter change, a link update), the host computes a **change set** between the previous and the new revision:

```
ChangeSet {
  document_id, from_revision, to_revision,
  features_changed: [FeatureId],          // timeline features whose evaluation changed, in timeline order
  params_changed:   [{name, old, new}],
  bodies: [{
    body: BodyKey, state: unchanged | modified | added | removed | renamed{from},
    faces_removed:  [FaceKey], faces_added: [FaceKey], faces_changed: [FaceKey],
  }],
  metadata_changed: [key],                 // material, units, design metadata
}
FaceKey = {name, digest}                   // change-set notification only; not hashed into regional footprints
```

How it is computed cheaply:

1. **Gate on the timeline.** SolidCraft's evaluation already reuses a feature's result when its fingerprint (its definition, the values it reads and the prefix before it) is unchanged. A body whose producing results were all reused is `unchanged`, with no geometry work at all.
2. **Diff only modified bodies.** For each body that was re-evaluated, the host computes one whole-face digest per face, keyed by the face's history name. A face whose name and digest both match is unchanged. Digests are cached by the face's record identity, so an unchanged face is not re-hashed.
3. The change set lists face keys, not geometry. It is a few hundred bytes for an ordinary edit.

The change set is published as a `design.change_set` event on the control channel and to plugin listeners (an additive event next to the existing `design.changed`). **Correctness never depends on its delivery.** Events can be coalesced or missed; staleness (section 3.3) is computed by the host from stored footprints against the current design, and the change set only tells the host which footprints to re-check first.

### 3.3 Staleness detection: exact, cheap, never misses

**Principle.** An item is up to date exactly when everything its generator *read* is unchanged **and** every upstream producer it read is itself up to date. So the host records what was read, at the moment it was read, and compares that record against the current design and upstream dependency chain. Three properties make this sound:

1. **The regenerate sandbox closes the input set.** A `regenerate` job runs as a WebAssembly component in a **deterministic-only sandbox**: file system, network, wall-clock/monotonic clock, and random-source capabilities are **always denied** inside `regenerate`, even if the user granted those capabilities to the plugin for other interactive commands (such as posting a file to disk or importing a tool catalogue). Any external input a plugin needs must be imported into recorded plugin storage *before* regeneration starts. Inside `regenerate`, the component's only inputs are its arguments and recorded host calls; it cannot observe unrecorded external state, so a footprint cannot be incomplete by omission.
2. **Reads are region-scoped and exact.** Geometry is read through `geometry@0.1` (below). Every geometry read names either a bounded region (an axis-aligned box in the item's frame), a surface-parameter query (`face-info`), or a whole-body read (`body-record`). The host answers from exact geometry and records only what the call actually observed: stable face names paired with their *region digest* (for bounded reads) or *surface digest* (for `face-info`), never whole-face digests on regional reads.
3. **Comparison is bitwise.** Digests are SHA-256 of a canonical byte form of the exact record. Any change in any bit is a change. The cost of a false "stale" is one regeneration; the cost of a false "up to date" is a crash into a fixture. The design accepts the first to make the second impossible.

**The footprint** of one item after a successful generation:

```
Footprint {
  generator: {plugin_id, component_digest, entry, generator_version},
  host:      {host_api, kernel_version},
  args_digest,
  refs:      [{GeoRef, outcome, resolved: [FaceName]}],                 // stable names + outcome, no whole-face digest
  face_info: [{body, name, surface_digest}],                            // recorded by face-info (surface + orientation only)
  regions:   [{body, frame, box, faces: [{name, region_digest}]}],      // stable face name + region digest only
  params:    [{name, value_digest}],
  metadata:  [{key, value_digest}],
  storage:   [{path, value_digest}],                                    // plugin data read: tool, setup, stock, op settings
  upstream:  [{item, result_stamp, result_digest}],                     // upstream producer's stamp AND result digest
}
stamp = SHA-256(canonical(Footprint))
```

**Why whole-face digests stay out of regional stamps.** `FaceKey = {name, digest}` in `ChangeSet` carries a whole-face digest only so the host can tell quickly which faces changed at all. Inside `Footprint`, `refs` stores only the resolved stable `FaceName` list and resolution outcome, `face_info` stores the face's surface equation and orientation (`surface_digest`), and `regions` stores each intersecting face's stable `name` paired with its `region_digest`. Thus in Test 1.2 (a far hole drilled in the top face), `ChangeSet` reports `F2:top` as changed, the host looks up footprints referencing `F2:top` by `name`, recomputes `F2:top`'s `region_digest` inside the pocket's box Ω, gets the exact same `region_digest`, and recomputes the **exact same `Footprint` and `stamp`**—so the pocket stays **Up to date**. (If a generator asks for a face's full trim boundary or calls `body-record`, the host records a whole-face or whole-body region so any edit anywhere on that face/body marks it stale.)

**Region digest.** The region digest of a face for a region Ω hashes the face's surface definition, its orientation, and only those trim loops whose *influence bounds* meet Ω, in a canonical order. A loop's influence bound is the exact bound of the surface patch over the loop's parameter box (for a plane, simply the loop's bounding box). A loop whose influence bound misses Ω cannot change which points of the face lie in Ω, so leaving it out loses nothing. Computing influence bounds is a kernel primitive and goes in solidcore, as SolidCraft's layer rules require.

**Fine reads stay cheap.** A gouge check may ask millions of distance questions. Each is a batch call over a buffer (`geometry.distance_batch`, RFC 0015 buffers). The host records only the union of the query regions (each point's ball of the asked radius), merged into a few boxes. Merging only grows boxes, which can only add false "stale", never remove a true one. A query with no radius (a global nearest) records the whole body.

**Transitive upstream validation.** Recording `upstream: [{item, result_stamp, result_digest}]` closes the stale-producer gap:

- Suppose item B (a finishing setup or rest-machining op) read the cached published body of upstream item A (a roughing setup or wire EDM cut-off). When a design edit changes A's inputs, A immediately becomes **Stale**, even though A's cached result bytes (and `result_digest`) have not changed yet because A has not been regenerated.
- **Validity rule:** An item is **Up to date** if and only if (a) its own direct footprint (`refs`, `face_info`, `regions`, `params`, `metadata`, `storage`, `generator`, `host`, `args_digest`) matches the current design, **and** (b) every entry `{item: u, result_stamp, result_digest}` in `upstream` refers to an upstream item `u` that is itself **Up to date** (recursively in topological order of the dependency graph) with current stamp equal to `result_stamp` and published result equal to `result_digest`.
- Therefore, as soon as A becomes stale (or needs attention, or fails), B immediately becomes **Stale** with reason naming A and A's upstream cause—before A is regenerated. Cycles in `upstream` are rejected at registration time.

**Checking after an edit.** The host keeps an R-tree of every footprint region, per body and frame, plus a reverse dependency graph of `upstream` edges. For a change set:

- each removed or changed face `name` is looked up in a `(body, name) → items` index (covering `refs`, `face_info` and `regions`);
- each added face's exact bounds are probed against the R-tree;
- each changed parameter, metadata key or plugin-storage path is looked up in its own index;
- direct candidates have their refs, `face_info` and `region_digest` entries recomputed against the current design;
- any item whose status changed (to stale, needs attention or failed) propagates along the reverse `upstream` graph so every transitive downstream consumer is marked **Stale** immediately.

Everything else keeps its status without being touched. The work is proportional to the size of the change, not the size of the design.

**Frames.** Region boxes and digests are taken in the item's own frame (a setup's work coordinate system), and a body's digest pairs its local record with the digest of its placement relative to that frame. Moving a component together with the setup that is attached to it therefore changes nothing; moving it relative to the setup changes the placement digest, and every item reading that body goes stale.

**Backstops** (a never-miss claim needs evidence, not only an argument):

- On open, after a host or plugin update, and on demand (`manufacture.verify`), the host re-checks every footprint and the full dependency graph in topological order from scratch, ignoring the indexes.
- **Export gate:** before writing a byte of posted output, the host recomputes from scratch the footprints and stamps of every item in the program **and the entire transitive closure of their upstream producers**. If any item or upstream producer is not up to date, the export is refused naming every stale or needs-attention item (including upstream producers).
- A property test in CI (section 7) runs random edit sequences on invented parts and, for every item the host reports up to date, regenerates it (and its upstream chain) from scratch and requires a byte-identical result. Expected mismatches: zero.
- Generators must be deterministic: inside the deterministic-only regenerate sandbox, the same footprint gives the same bytes. The property test enforces it.

**Why the host owns this.** CamCraft's existing digest is a good, conservative design, but it is a single 64-bit `DefaultHasher` value that is "not a cross-version identifier" and covers whole models. Moving the computation into the host gives one 256-bit, persisted, explained answer that the post gate, the UI, agents and every CAM plugin share, and it lets the answer be finer (region-scoped) without trusting each plugin to list its inputs.

### 3.4 Background-regenerate framework

A regenerate request creates one **job** per item, in topological dependency order (an item that reads another item's result runs only after that upstream item succeeds and is adopted).

1. The job takes an immutable snapshot of the design at the current revision (the evaluated model is already shared and copy-on-write) plus the current adopted results of its upstream producers.
2. It runs the plugin's declared `regenerate` entry in its own deterministic-only component instance, on a worker thread (a web worker in the browser build). Independent items run in parallel, up to the worker count; WebAssembly components do not need threads of their own for this.
3. All geometry, parameter, storage and upstream reads go to the snapshot and are recorded into the footprint.
4. On success the plugin returns its result as a buffer (a toolpath, an in-process body, a post output) plus a small summary.
5. **Adoption.** The host checks the new footprint against the *current* design and current upstream stamps, not the snapshot. If the user edited something outside the footprint while the job ran and all upstream producers remain up to date at the recorded `result_stamp`, the result is adopted as up to date. Otherwise the result is adopted as stale, with the reason "the design changed while this was regenerating", and the scheduler may run it again if the user asked for "all stale".
6. Adoption writes the result as a cache blob in the plugin's storage (RFC 0015 section 5, `cache: true`) and the footprint into host data. It is not an undo step: results are derived data, like the model cache.

**Result cache.** The host keeps up to N earlier results per item keyed by stamp. After an undo, the item's current stamp (and its upstream producers' stamps) often matches an earlier result exactly; the host adopts it at once and the item is up to date again with no job.

The window thread only moves state; it never waits on a job. Progress, partial overlays (a toolpath growing on screen) and cancel use the operations panel exactly as RFC 0015 section 6 describes. The 10-minute job deadline from RFC 0015 becomes a per-plugin declared budget within the user's ceiling, as RFC 0002 section 6d already proposes for background roles.

### 3.5 The plugin seam

The seam is `craft:plugin`, extended with four **additive** capabilities. Each is its own WIT interface, so a plugin imports only what it uses and older plugins keep loading.

| Capability | Interface (host side) | Provides |
|---|---|---|
| `geometry@0.1` | `geometry` | Exact, recorded reads: `resolve(refs)`, `face-info(ref)` (surface type and exact parameters: a plane's point and normal, a cylinder's axis and radius; recorded as `surface_digest`), `region-faces(body, frame, box)` (recorded with `region_digest`), `section(body, plane)` as exact curves, `distance-batch(points, radius)`, `ray-batch`, `body-record(body, frame)` (the solidcore-record bytes, footprinted as the whole body). No kernel types cross the seam: records are bytes in a versioned format the host names. |
| `derived@0.1` | `derived`, `derived-provider` | The plugin registers its derived items (`id`, label, kind, parent, reference slots with arity, declared upstream dependencies). The host owns their status, reasons, browser rows and regenerate commands. The plugin exports `regenerate(item) -> result`, executed in the deterministic-only sandbox (section 3.3). |
| `change-set@0.1` | event | `design.change_set` (plus active-design switch notice) delivered to a declared read-only listener, for cache invalidation and panel refresh. Never needed for correctness. |
| `manufacture@0.1` | `workspace-contribution` | Declares the plugin as a CAM process under Manufacture, its ribbon tabs and panels in that workspace, under RFC 0015's limits and badges. |

Plugins still change the design only through engine commands, so every edit stays undoable and journaled. A plugin cannot read another plugin's storage. Where two setups or plugins work on the same shop state, both read the host-owned manufacturing variant or published in-process body.

**Published bodies.** `derived@0.1` also lets an item publish an **in-process body** through the host (for example, Setup 1 publishes the roughed and drilled body, or a wire EDM setup publishes the separated part with its cut-off stub). Downstream setups read it through `geometry@0.1` like any design body, and their footprints record both the regions they read of it and the publishing item's `{item, result_stamp, result_digest}` in `upstream`. Staleness therefore flows transitively down the multi-setup chain with no plugin-to-plugin calls.

The host API never exposes truck or any other kernel internal. Exact geometry crosses the seam as SolidCraft's reference strings, SolidCraft's measured values and solidcore-record bytes, which are already SolidCraft's public "geometry as data" form and already the preferred body format in `.craftx`.

### 3.6 Save-format hooks

| Data | Where | Format change |
|---|---|---|
| Plugin data (tools, operations; setups are host data from RFC 0023) | `plugins/<id>/data.json` in the `.sc` container | none: RFC 0015 `storage@0.1` exists |
| Cached results | `plugins/<id>/blobs/...`, `cache: true` | none |
| Derived-item registry and footprints (host-owned) | `manufacture/derived.json` | **one new file:** `crates/doc/src/format/pending/manufacture-derived-items.rs` |
| Manufacturing variants (section 5) | timeline data of the design | **one new file:** `crates/doc/src/format/pending/manufacturing-variants.rs` |
| Permanent design id (from RFC 0001) | design metadata | **one new file:** `crates/doc/src/format/pending/design-source-id.rs` |
| Process plan and releases | `manufacture/plan.json` | **one new file:** `crates/doc/src/format/pending/manufacture-process-plan.rs` |

Each file starts with the `//!` note the format rules require. An older release opens such a design with its usual warning, keeps what it cannot read and saves it back unchanged. A design with Manufacture data opened where the plugin is missing behaves as RFC 0015 already says: the design opens, a quiet banner names the plugin, and its data survives a save. Footprints are kept so that a reopened design shows the right status without regenerating; the open-time full check (3.3) confirms them, and a changed kernel version simply makes items stale.

### 3.7 API versioning

- The contract is: the `craft:plugin` WIT package, the capability strings, the JSON schemas of the `manufacture.*`, `plan.*`, `ref.*` and `geometry.*` commands, the change-set schema and the `.craftx` manifest.
- Versions follow semantic versioning. While at 0.x, a minor version may break the one before (the rule `craft-plugin`'s WIT already states). The host keeps running components built against the previous minor, as it already runs 0.1 components.
- New items in a stable package carry `@since` gates; removals go through `@deprecated` first and stay for at least two host minor releases.
- **1.0 needs two shipped consumers.** The manufacturing capabilities are frozen as 1.0 only after two independent CAM plugins (for example CamCraft plus a second plugin such as Carvepath) have shipped against them. One consumer cannot tell a general API from its own shape.

### 3.8 The `.craftx` path for standalone use

The in-app path is primary. `.craftx` stays as the exchange for anyone running CamCraft as its own application, for agents and CI, and for the browser hand-off RFC 0001 described. Three additions make it carry the same guarantees:

1. `faces.json` gains each face's `digest` and loop digests (the inputs of region digests), so two exchange revisions can be diffed into the same change set offline.
2. A small app-agnostic crate, `craft-changeset` (in SolidCraft's repository, like `craft-plugin`, with `cargo xtask layers` forbidding any SolidCraft dependency), implements digests, change sets and footprint checks. Standalone CamCraft links it and gets the same staleness answer as the plugin does.
3. An optional `plugins/<id>/` part carries the plugin's own data, so a design's CAM data can travel to a standalone CamCraft and back without loss.

The manifest stays `craft-exchange/1`; these are new optional parts and fields, which RFC 0001 already allows as minor additions.

---

## 4. CamCraft's side

### 4.1 What CamCraft brings

CamCraft is a large Apache-2.0 Rust workspace. The parts this proposal uses are already separated from its application layer:

| Crate | Role here |
|---|---|
| `camcraft-cl` | The move model and the machine-neutral intermediate path |
| `camcraft-tools` | Cutters and hole-making cycles as data |
| `camcraft-motion` | The generators: 2D pockets and profiles, 3D depths, waterline and parallel finishing, drilling, wire EDM, and more. Model and tool in, path out; no ECS |
| `camcraft-sim` | Stock simulation, rest material, verification; no ECS |
| `camcraft-post` | The post engine and machine definitions |
| `camcraft-geometry` | Mesh and 2D geometry; today also STEP and SolidCraft-model import through `camcraft-kernel` |

`camcraft-app` (the ECS document, commands, MCP and project file) and `camcraft-ui` stay what they are: the standalone application.

### 4.2 What CamCraft would change

| Change | Why | Size |
|---|---|---|
| **A `camcraft-plugin` crate** building a `craft:plugin` workbench component, with no Flecs dependency. It keeps CamCraft's document as plain serde data in plugin storage and calls the existing ECS-free crates. | The component must build for the host's wasm targets; the host's app code is Rust-only. The generators are already ECS-free, so the work is the orchestration that today reads the ECS world (boundaries, heights, setups, ordering). | Large; can grow one operation family at a time |
| **Exact geometry for decisions.** Floor depths, wall positions, hole diameters and axes come from `geometry.face-info` and exact sections, not from facets. Gouge and containment verification runs against exact `distance-batch` queries. A mesh may still accelerate generation, but only with a certified chord bound inside the tolerance budget, and the result is verified against exact geometry before it is adopted. | SolidCraft's rule: model decisions use exact geometry; a mesh is for display and preview. It is also CamCraft's own "never gouge" directive made provable. | Large; done per operation family |
| **Picks are SolidCraft references first.** A pick stores a `GeoRef` with arity. Facet-hash ids remain for meshes CamCraft imports itself. | CamCraft already follows picks by SolidCraft face names when the names leave no doubt; this makes the name the identity rather than the fallback. | Medium |
| **Inputs through the host.** Tool, setup, stock and previous-operation data are read through recorded storage paths, so the host's stamp covers them. CamCraft's own stamp becomes a cross-check in tests. | One staleness answer for UI, agents and the post gate. | Small |
| **No second kernel in the component.** The plugin build leaves out `camcraft-kernel`'s pinned solidcore fork and its truck reference implementation; exact geometry comes from the host. | One implementation per geometric job, one kernel version per answer, and no kernel version skew between the design and its toolpaths. | Small (feature flags) |
| **Posting as an export slot** (RFC 0015 section 4), refused by the host's export gate unless every operation in the program and its transitive upstream producers are up to date. | The gate must not depend on the plugin remembering to check. | Small |
| **Crate metadata.** Add `license = "Apache-2.0"` to each crate's `Cargo.toml`. | So the host's licence tooling can read it without opening the LICENSE file. | Trivial |

The standalone application keeps working throughout. Nothing here asks CamCraft to remove features or to change its own process.

### 4.3 Text and labels

Labels and parameter names shown inside SolidCraft's workspace go through SolidCraft's message catalogs and its text review, like every other string the host shows. CamCraft's own provenance records (each module's one-line source note and its decision files) are the evidence a reviewer needs.

---

## 5. The manufacturing variant and multi-setup process plans

A **manufacturing variant** is a shop-side copy of a design body that lives in the same `.sc` design, follows every design edit, and carries the changes a shop makes and a designer should never see: stock, filled holes, machining allowance, carrier tabs and fixtures.

### 5.1 How variants work

- A variant is a **second short timeline that starts from the evaluated design body**. Its features ("shop features") are ordinary SolidCraft features evaluated by the same engine, on a copy, after the design timeline. The design itself is never changed.
- Shop features in the first version:

| Shop feature | Use | Built from |
|---|---|---|
| Fill holes and pockets | Leave small holes for drilling later, or close holes that a later setup machines | existing delete-face and patch operations |
| Add material to faces | Finish allowance or carrier tab for fixturing and later cut-off | face offset / extrude |
| Stock body | Box, cylinder or offset stock around the variant | primitives and offsets |
| Fixture bodies | Vises, soft jaws, plates, clamps as linked components | Insert Design links |

- Faces made by shop features get history names of their own (for example `V1:fill:F7:wall`), so references into a variant are as persistent as references into the design.
- Shop features reference design faces with the same `GeoRef` rules. If a designer deletes the hole a "Fill" feature filled, that shop feature needs attention, by name. It is never re-aimed.
- CAM setups reference **variant** bodies (or published in-process bodies from earlier setups), not design bodies directly when shop stock or allowances differ. An edit to the design re-evaluates the variant; only faces that really changed get new digests; only items whose footprints meet them go stale.
- One design can hold several variants: for example, one for Setup 1 with holes filled and stock allowance added, and one for Setup 3 with fixture jaws attached.

### 5.2 Multi-setup machining, wire EDM and finishing, versioned as one chain

**The flow.**

1. A variant adds finish allowance and a carrier tab or raw stock to the base model.
2. Setup 1 (CNC roughing and drilling in a vise) generates its toolpaths and publishes **in-process body 1**: the stock minus what its verified paths removed, computed by stock simulation and published through the host (`derived@0.1`).
3. Setup 2 (wire EDM cut-off) takes in-process body 1 as stock and separates the part from its carrier tab along a cut plane, publishing **in-process body 2** (the separated part with its cut-off stub).
4. Setup 3 (CNC finishing in soft jaws or a fixture) takes in-process body 2 as stock, removes the stub, and finishes the allowance faces, publishing the **finished in-process body**.
5. A final plan check compares the last in-process body with the base model and reports remaining stock per face. Anything left that the design does not have is flagged; anything removed that the design needs is an error that blocks release.
6. Posted programs for every CNC and EDM setup are written from the same revision through the host export gate.

**Linked versioning.** Three mechanisms, all host-owned:

- **The chain is the footprints and upstream stamps.** Every item's footprint lists `{item, result_stamp, result_digest}` for every upstream item it read. A design edit that moves one wall makes that variant face change; Setup 1 operations whose regions meet it go stale immediately; and every downstream setup reading Setup 1's published in-process body goes stale immediately via the transitive upstream rule (section 3.3), with the reason traced back to the design edit.
- **Releases.** `manufacture.release {name, items}` records an immutable entry in the design: the design revision, and the stamp of every item in the chain (setups, operations, posts). A release never changes. The browser shows whether the current state still matches it ("Outdated by 2 items", listing them). Releases are saved in the host's **`manufacture/plan.json`** (matching section 3.6), so they travel with the design and are versioned by whatever version control holds the `.sc` file.
- **Outputs carry their lineage.** Every posted program (as a header comment in the post's own syntax) carries the design's permanent id, its revision, the release name if any, and the stamp of the item that produced it. A program found on a machine can be traced to the exact design revision and setup that produced it, and `manufacture.trace {stamp}` answers which items and which release it belongs to.

### 5.3 Ownership and format

Variants are modelling, so they belong to SolidCraft: host data, host commands (`variant.create`, `variant.add_feature`, ...), host undo. They are shown in the Manufacture browser above the setups. They need one format file (section 3.6).

### 5.4 What a variant is not

It is not a second design file, not an exported copy and not a mesh. It is exact geometry, re-evaluated on every edit, saved inside the design it came from.

---

## 6. Governance and licences

### 6.1 Licences

| Project | Licence | Effect |
|---|---|---|
| SolidCraft | MIT OR Apache-2.0 for code; a brand licence for the name, logo, app icon and interface icon artwork | Any plugin may link `craft-plugin` and use the WIT. Plugins may not reuse SolidCraft's interface icon artwork outside SolidCraft without permission. |
| CamCraft | Apache-2.0 | May depend on SolidCraft's MIT OR Apache-2.0 crates. SolidCraft does not depend on CamCraft, so CamCraft's licence places no condition on SolidCraft. A CamCraft component shipped alongside SolidCraft keeps its NOTICE. |

Both use only licences on the Apache "Category A" list in their dependency trees (MIT, Apache-2.0, BSD, ISC, BSL-1.0) and no GPL, LGPL or AGPL code, checked by `cargo xtask licences` on the host and `cargo deny` in the plugins. Standards are cited and never copied.

### 6.2 Who decides

| Question | Decides | Process |
|---|---|---|
| A change to the host API (WIT, capabilities, command schemas, change-set schema, `.craftx`) | SolidCraft maintainer | An RFC in `tangency-labs/solidcraft/docs/rfcs`, with a **consumers** table naming reviewers from shipped CAM plugin consumers (starting with CamCraft). Acceptance needs the host maintainer's decision and no unresolved blocking concern from a consumer after a final comment period of 10 days. |
| Anything inside CamCraft | CamCraft maintainer | CamCraft's own issue, PR and decision-record process, unchanged |
| A change that touches both repositories (for example a new geometry read) | SolidCraft first, then consumers | Host RFC first; consumers adopt in their own repositories afterwards |

The process is modelled on the Rust project's: substantial changes go through a written RFC, discussion happens in the pull request, and a final comment period gives everyone a last chance to raise a concern before the decision.

### 6.3 Compatibility in practice

- **Contract tests in both directions.** Each consumer publishes a pinned test component and its expected results (closed-form values, as in section 7). The host's CI runs them offline, from vendored files. Each consumer's CI runs against the host's nightly build.
- **A compatibility table** in the host's documentation: host version, `craft:plugin` version, capability versions, and the plugin versions known to work.
- **Deprecation** as in 3.7. A host release never drops a capability a published consumer still uses without a replacement that has shipped for two minor releases.
- **Security and approval** stay the host's: install review, permissions, budgets and the badge on every plugin panel follow RFC 0002 and RFC 0015, for first-party and third-party plugins alike.
- **Shared crates** (`craft-plugin`, `craft-plugin-wasm`, the proposed `craft-changeset`) start in SolidCraft's repository and move to their own repository, as solidcore did, when a second app needs to release on its own schedule.

---

## 7. Phased plan

Every phase has one deliverable, one owner and acceptance tests whose expected values are derived by hand below each test. No expected value is taken from the code under test. "Block" means an invented test part: a block 100 × 60 × 20 mm, centred on the origin in X and Y, bottom face at Z = 0.

### Phase 0: Agreement

| | |
|---|---|
| Deliverable | This RFC accepted (status Accepted) in `docs/rfcs/`, and a matching decision record in CamCraft's `docs/decisions/` |
| Owner | SolidCraft and CamCraft maintainers; proposer drafts |
| Acceptance | (a) The SolidCraft maintainer approves the Manufacture workspace shell and host API. (b) The CamCraft maintainer agrees to the plugin build and to reference-first picks. (c) Open questions in section 8 each have an answer or an owner. |

### Phase 1: References, change sets and footprints (headless)

| | |
|---|---|
| Deliverable | `ref.resolve`, face and region digests (influence bounds in solidcore), `design.change_set`, footprints (without whole-face digests in regional stamps), deterministic-only regenerate sandbox rules, R-tree staleness check, transitive upstream validation, `manufacture.status`, the backstops; `craft-changeset` crate; one in-repo toy plugin fixture |
| Owner | SolidCraft |

| Test | Set-up | Expected (derivation) |
|---|---|---|
| 1.1 Unrelated parameter | Block; add a parameter `note = 5` used by nothing; change it to 6 | 0 bodies modified; toy item stays up to date (no feature reads it, so every fingerprint is reused) |
| 1.2 Far hole | Block with pocket 40 × 20 × 5 at the centre; toy item's region = pocket grown by tool radius 3 + clearance 2 = X ∈ [−25, 25], Y ∈ [−15, 15]. Add a Ø6 through hole at (−40, −20) | Hole loop bounds X ∈ [−43, −37]: max −37 < −25, so disjoint. Change set: 1 face added (the hole wall), 2 changed (top and bottom). Footprint stores `F2:top` by stable name + region digest (no whole-face digest); region digests of top and bottom for Ω are unchanged; recomputed stamp matches bitwise. Item **up to date**. |
| 1.3 Near hole, outside | Same, hole at (−28.5, 0) | Bounds X ∈ [−31.5, −25.5]; gap 0.5 mm > tolerance. **Up to date.** |
| 1.4 Near hole, inside | Same, hole at (−27.5, 0) | Bounds X ∈ [−30.5, −24.5]; overlaps by 0.5 mm. **Stale**, reason names the top face and the hole feature. |
| 1.5 Rigid move with frame | Move the block's component 10 mm in X with the toy setup frame attached to it | Local records and relative placement unchanged → **up to date** |
| 1.6 Rigid move without frame | Same move, frame fixed in the world | Placement digest changes → **stale** |
| 1.7 Split face | A 4 mm wide slot across the pocket floor in Y | Floor splits into 2 pieces of (40 − 4) / 2 × 20 = 360 mm² each (sum 720 = 800 − 80). Ref with `arity: one` → **needs attention** naming the floor; with `arity: pieces` → 2 resolved faces, **stale** |
| 1.8 Missing | Delete the pocket feature | Floor ref `missing` → **needs attention** naming the face and the deleted feature |
| 1.9 Undo | Edit as 1.4, regenerate, undo | Stamp equals the earlier result's stamp → **up to date** with no job |
| 1.10 Never-miss property | 10 000 random edit sequences over the invented parts (seeded, reproducible) | For every item reported up to date, a fresh regeneration is byte-identical to its cached result: **0 mismatches** |
| 1.11 Stale upstream producer | Toy item B reads cached result of upstream item A (`result_stamp = S_A`). Edit A's input (as 1.4) without regenerating A | A becomes **Stale**; B immediately becomes **Stale** (reason names A) even though A's cached result bytes have not changed; exporting B alone is refused by the export gate naming A and B |
| 1.12 Sandbox closes external inputs | Toy plugin granted clock/network for an interactive command tries to read clock or network inside `regenerate` | Denied by the regenerate sandbox; `regenerate` sees only recorded host calls |

### Phase 2: Background regeneration and the Manufacture shell

| | |
|---|---|
| Deliverable | Job scheduler (desktop threads, web workers), adoption against the current design, result cache, `manufacture.regenerate / wait / cancel`, `ref.repick`, capabilities `geometry@0.1`, `derived@0.1`, `change-set@0.1`, `manufacture@0.1`, the host-drawn workspace shell (integrating RFC 0023's setups panel) with status column, reasons and banner, the export gate, the format files |
| Owner | SolidCraft |

| Test | Set-up | Expected (derivation) |
|---|---|---|
| 2.1 Toy contour length | Toy plugin offsets the outline of a 40 × 20 face outward by r = 3 with round corners | L = 2(40 + 20) + 2π·3 = 120 + 6π = **138.849556 mm** (±1 µm) |
| 2.2 Off-thread | Job held on a test barrier | The harness renders ≥ 10 frames and accepts an unrelated edit while the job is blocked (no wall-clock timing) |
| 2.3 Edit during job, outside | Release the barrier after the far-hole edit of 1.2 | Result adopted **up to date** |
| 2.4 Edit during job, inside | Same with the inside edit of 1.4 | Adopted **stale**, reason "design changed while regenerating" |
| 2.5 Export gate | One item (or its upstream producer) stale in a program | Export refused; the error names every stale item; 0 bytes written |
| 2.6 No dialogs | `manufacture.regenerate` on a needs-attention item over MCP | Refusal with reason; no form opened |
| 2.7 Browser build | `cargo xtask wasm`, `web-offline-test` with the toy plugin | Same results as 2.1–2.5 |

### Phase 3: CamCraft as a plugin, 2.5D first

| | |
|---|---|
| Deliverable | `camcraft-plugin` component: setups, stock, tool library, pocket, contour, drilling, posting as an export slot, all on exact reads |
| Owner | CamCraft |

| Test | Set-up | Expected (derivation) |
|---|---|---|
| 3.1 Floor depth | Block, pocket 40 × 20, 5 deep from the top | Floor Z = 20 − 5 = **15.000** read from the exact plane |
| 3.2 Finish pass length | Same pocket with 5 mm corner radii, flat end mill Ø6 | Tool centre path: straight runs (40 − 10) and (20 − 10), corner radius 5 − 3 = 2: L = 2(30 + 10) + 2π·2 = 80 + 4π = **92.566371 mm** |
| 3.3 Wall clearance | Same | Minimum exact distance from tool centre to walls = **3.000 mm** (−0 / +1 µm) |
| 3.4 Drill points | 4 × Ø6 holes on a 30 × 10 rectangle | 4 points at (±15, ±5), depth to the exact hole bottom |
| 3.5 Edit and regenerate | Pocket depth 5 → 6 | Pocket **stale** naming the floor; after regeneration floor Z = **14.000**; drilling ops unchanged and **up to date** (their regions do not meet the pocket) |
| 3.6 Lost floor | Delete the pocket feature | Pocket **needs attention**; post refused |

### Phase 4: Manufacturing variants

| | |
|---|---|
| Deliverable | Variant timeline, shop features (fill, add material, stock, fixtures), browser rows, format file |
| Owner | SolidCraft |

| Test | Set-up | Expected (derivation) |
|---|---|---|
| 4.1 Fill a hole | Block with one Ø6 through hole | Design volume 120 000 − π·3²·20 = **119 434.513 mm³**; variant with the hole filled **120 000 mm³** |
| 4.2 Allowance | Variant adds 0.5 mm to the top face | **123 000 mm³** (+100 × 60 × 0.5) |
| 4.3 Follows the design | Change block length 100 → 110 | Variant = 110 × 60 × 20.5 = **135 300 mm³**; CAM items on the variant's top face **stale**, others per their regions |
| 4.4 Lost target | Delete the hole the fill feature filled | Fill feature **needs attention** by name; never re-aimed |

### Phase 5: Multi-setup process plans, in-process bodies, wire EDM and releases

| | |
|---|---|
| Deliverable | Process plan (`manufacture/plan.json`); published in-process bodies in `derived@0.1`; CamCraft setups chained step to step (roughing, wire EDM cut-off, fixture finishing); `manufacture.release` (saved in `manufacture/plan.json`) and `manufacture.trace`; lineage in post headers |
| Owner | SolidCraft (published bodies, process plan, releases, lineage), CamCraft (in-process bodies, wire EDM cut-off, fixture setups) |

Set-up for all rows: Block 100 × 60 × 20 mm (X ∈ [−50, 50], Y ∈ [−30, 30], Z ∈ [0, 20]) with one Ø6 through bore at (0, 0). Variant adds 2 mm stock on top (Z = 22) and a 4 mm carrier tab at the bottom (Z ∈ [−4, 0]). Setup 1 (vise) face-mills top to Z = 20.5 (leaving 0.5 mm finish stock) and drills the Ø6 bore through Z ∈ [0, 20.5], publishing in-process body 1. Setup 2 (wire EDM cut-off) cuts across X at Z = −1.5 with 5 mm lead-in and lead-out, leaving a 1.5 mm stub below Z = 0, publishing in-process body 2. Setup 3 (fixture) faces off the 1.5 mm bottom stub to Z = 0 and finish-faces the 0.5 mm top stock to Z = 20.

| Test | Set-up | Expected (derivation) |
|---|---|---|
| 5.1 Chained stock | Setup 3 reads in-process body 2 from Setup 2 | Bottom facing op reads **1.5 mm** stock below Z = 0; top finish op reads **0.5 mm** above Z = 20 |
| 5.2 Wire EDM cut-off path | Wire EDM cut along X at Z = −1.5, 5 mm lead-in and lead-out | Wire path length 100 + 2 × 5 = **110 mm**; minimum exact distance from wire to part bottom (Z = 0) = **1.5 mm** |
| 5.3 Upstream change | Move wire EDM cut plane Z = −1.5 → −2.0 | Setup 2 (EDM) and Setup 3 bottom facing both become **stale** immediately (2 items, before Setup 2 regenerates); Setup 1 stays **up to date**. After regenerating, Setup 3 bottom stock = **2.0 mm** and EDM clearance = **2.0 mm** |
| 5.4 Unrelated design edit | Cut a 2 × 2 × 2 mm notch at X ∈ [48, 50], Y ∈ [−1, 1], Z ∈ [9, 11] | Bore region (\|x\| ≤ 4, \|y\| ≤ 4), top-face region (Z ∈ [19, 23]) and EDM region (Z ∈ [−3, 0]) are all disjoint from the notch: drilling, top finish and EDM cut-off all stay **up to date** |
| 5.5 Release and lineage | Release "R1" before 5.3, then apply 5.3; regenerate and post Setup 3 | `manufacture.release` status lists exactly the **2** affected items of 5.3 as outdated; R1's recorded stamps in `manufacture/plan.json` are unchanged. Posted header carries design id, current revision and stamp; `manufacture.trace` maps it back |
| 5.6 Plan check | Compare in-process body with base model before and after Setup 3 top finish | Before top finish: bore remaining stock = **0 mm**, bottom = **0 mm**, top = **0.5 mm** (flagged). After top finish: **0 mm** everywhere; release allowed |

### Phase 6: Standalone and browser paths

| | |
|---|---|
| Deliverable | `.craftx` digests and plugin parts; standalone CamCraft computing staleness with `craft-changeset`; browser hand-off |
| Owner | SolidCraft and CamCraft |
| Acceptance | For the edits of tests 1.2 to 1.8 and 1.11, the change set and the item statuses computed offline from two `.craftx` revisions equal the in-app results exactly. |

---

## 8. Risks and open questions

### 8.1 Risks

| Risk | Mitigation |
|---|---|
| **Spurious "stale"** from bit-level noise when an unrelated edit re-evaluates a body | Accepted by design (safe direction). Phase 1 measures the rate on the invented parts; if it is high, the fix is in the kernel's determinism, never in looser comparison. |
| **Generator non-determinism** (thread scheduling, hash-map order, floating-point reassociation) | Deterministic-only regenerate sandbox denies clock/random/network/fs; test 1.10 fails loudly on any mismatch. |
| **Performance of exact reads across the seam** | Batch calls over buffers; region recording instead of per-call recording; measured with the method in SolidCraft's performance rules before any claim. |
| **CamCraft's port is large** | The plugin grows one operation family at a time; the standalone app keeps every feature meanwhile. |
| **Web build** | Every capability ships with its web path at the same time (RFC 0015 rule); jobs use web workers. |
| **Influence bounds on curved faces** are a new kernel primitive | One implementation, in solidcore, with its own tests; until it lands, curved faces use their whole exact bounds (more false "stale", never fewer true ones). |
| **Scope creep** (five-axis, turning, additive build prep) | Out of scope for this RFC; each needs its own RFC. |

### 8.2 Open questions for the SolidCraft maintainer

1. Is Manufacture acceptable as a **host** workspace in the switcher next to Design, Drawing and Render, with CAM plugins as its processes and RFC 0023's setups panel registered inside it? RFC 0015's open question 1 placed plugin workspaces either beside the built-ins or under "More"; this proposal asks for a third shape.
2. Should the host compute region digests and influence bounds from the start, or would you rather the first version use whole-face digests and accept more false "stale"?
3. Is `geometry@0.1` the right shape, or should exact reads stay plain engine commands (`model.faces` and new siblings) called through `run`, with the host recording them the same way?
4. Should regenerated results be undo steps? This proposal says no (derived data, like the model cache).
5. May `craft-changeset` start in this repository, under the same rule that keeps `craft-plugin` free of SolidCraft dependencies?
6. Which body identity should references use long-term: component path plus body name with remapping, or a new permanent body id?

### 8.3 Open questions for the CamCraft maintainer

1. Would you accept a `camcraft-plugin` crate with no Flecs dependency, built from the existing ECS-free crates, rather than compiling the application layer into the component?
2. Are you willing to make SolidCraft references the primary identity of picks on SolidCraft geometry, with facet hashes kept for meshes CamCraft imports itself?
3. Which operation families should come first after 2.5D: 3D roughing and finishing, wire EDM, or turning?
4. Should the host's stamp replace CamCraft's own operation digest inside the plugin, or should both run, with CamCraft's as a cross-check?
5. Where should posts that users write live, so that a post is an export slot SolidCraft can approve like any other plugin capability?
6. What is the timing of your solidcore milestone, and does the plugin build drop the pinned solidcore fork in favour of the host's geometry reads?

### 8.4 Question for both

1. Do you agree that the manufacturing capabilities move to 1.0 only after two independent CAM plugins (for example CamCraft plus a second plugin such as Carvepath) have shipped against them?

---

## 9. Sources

Consulted to understand which capabilities exist and why. Nothing is copied from any of them; behaviour above is described in my own words.

**Project documents read (read-only)**
- tangency-labs/solidcraft: `AGENTS.md`; `docs/architecture.md`; `docs/layers.md`; `docs/rfcs/0001-craft-bridge.md`, `0002-plugins.md`, `0015-plugin-ui-workspaces.md`, `0018-send-to-app.md`, `README.md`; `.agents/skills/` (commands, file-formats, kernel-rules, layers, performance, ui, packaging); `crates/doc/src/history_names.rs`, `eval.rs`, `feature_refs.rs`, `format/pending/README.md`; `crates/craft-plugin` (`lib.rs`, `wit/plugin.wit`); `crates/craft-plugin-wasm/README.md`; `crates/ui-egui/src/workspace.rs`, `plugin_workspaces.rs`; `docs/control-protocol.md`; `LICENSE-BRAND`.
- NeoTech/Camcraft: `AGENTS.md` (clean-room protocol, prime directive, everything is a command, dependencies, code shape); crate manifests; `crates/app/src/operation/stamp.rs`, `operation/types/sel.rs`, `schema.rs`, `model_source.rs`, `source_faces.rs`; `crates/geometry/src/solidcraft.rs`, `source_follow.rs`; `crates/kernel/src/lib.rs`; `web/build-app-wasm.sh`.

**Persistent naming and associativity**
- D. Marcheix, G. Pierra, "A survey of the persistent naming problem", ACM Symposium on Solid Modeling and Applications, 2002. doi:10.1145/566282.566288
- S. H. Farjana, S. Han, "Mechanisms of persistent identification of topological entities in CAD systems: a review", Alexandria Engineering Journal 57(4), 2018, 2837–2849. https://doaj.org/article/bf42fdae16584d0ba2d824137aba6599
- J. Kripac, "A mechanism for persistently naming topological entities in history-based parametric solid models", Computer-Aided Design 29(2), 1997, 113–122.
- Y. Wang, B. O. Nnaji, "Geometry-based semantic ID for persistent and interoperable reference in feature-based parametric modeling", Computer-Aided Design 37(10), 2005, 1081–1093.
- D. Marcheix, "A persistent naming of shells", International Journal of CAD/CAM 6(1), 2006. https://www.lias-lab.fr/publications/7550/2006-CAD-CAM-Marcheix.pdf
- D. Mun, S. Han, "Identification of topological entities and naming mapping for parametric CAD model exchanges". https://dspace.kaist.ac.kr/bitstream/10203/6600/1/Identification%20of%20Topological%20Entities%20and%20Naming.pdf
- Automatic update and propagation of machining process models after modification, Int J Adv Manuf Technol (2015). doi:10.1007/s00170-015-7371-0

**Incremental and background recomputation**
- A. Mokhov, N. Mitchell, S. Peyton Jones, "Build systems à la carte: Theory and practice", Journal of Functional Programming 30, 2020. doi:10.1017/S0956796820000088
- Salsa incremental computation framework, red-green algorithm and durability: https://docs.rs/salsa/ and https://rust-analyzer.github.io/blog/2023/07/24/durable-incrementality.html

**Manufacturing data models**
- ISO 14649-10:2004, data model for computerized numerical controllers, general process data (workpiece, features, executables). https://www.iso.org/standard/40895.html
- STEP-NC overview. https://en.wikipedia.org/wiki/STEP-NC

**Governance, versioning and licences**
- Rust RFC process and final comment period. https://rust-lang.github.io/rfcs/ and https://lang-team.rust-lang.org/fcp-decisions.html
- WIT `@since`, `@unstable` and `@deprecated` gates. https://github.com/WebAssembly/component-model/pull/332 and https://bytecodealliance.org/articles/WASI-0.2.1
- ASF third-party licence policy (Category A). https://apache.org/legal/resolved
- Apache License 2.0 and GPL compatibility. https://apache.org/licenses/GPL-compatibility.html
