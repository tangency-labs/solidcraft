# Document, edits and persistence

**Proposed contract.** This document defines behavior that must agree across a headless process, the graphical editor and an agent patching files directly. The [native tool](../../tools/solidscript-native/README.md) exercises parameter edits, feature appends, scoped renames, editable hole rows and native base snapshots on a single solid. Project commands propagate source renames through linked files.

## One owner per model

A source project has one writable authority for each definition. In an unpacked project this is its `.solid` file. In a future source package it is the manifest's source entry. Existing native designs remain native until the user explicitly converts a copy. A cache, rendered mesh, intermediate graph and exported STEP file are disposable derivatives. Never pick between two competing definitions by timestamp.

Maintain three connected representations per revision.

| Representation | Keep | Purpose |
|---|---|---|
| Source snapshot | Original bytes, tokens and trivia, definition and expression spans, file revision | Text editing, diagnostics and exact preservation of untouched text |
| Typed graph | Stable nodes, authored expressions, resolved references, dependency edges, units and result roles | Incremental evaluation, previews, edit proposals and requirements |
| Native design | Parameters, sketches and constraints, timeline features, occurrence identities, topology ancestry and native properties | Actual modeling, viewing, exports and undo |

Persist the editable source and the minimum extra native state that has no reconstructible textual equivalent. A future profile that cannot preserve such state must refuse conversion or keep the source design in its original format. No second mutable model is permitted. An unsupported feature cannot be silently flattened.

## Identities and evaluation

Use project path, definition and lexical names for source references. The name `Plate.stock` identifies the declaration, while an occurrence path selects one instance. A caller changing an identifier should submit an explicit rename across the set of affected files. The editor first resolves the names in the original files, patches only the bound tokens and resolves the result again. Every reference must still reach the same declaration. A source-only project rename has no effect on closed files omitted by the caller.

The native prototype stores a generated `.solidcraft-ids` next to `design.solid`. Keep the pair together when committing or copying an editable native revision. The map records its version, source digest, owner, operation types, current bindings, retired names and generated dimension slots. A checksum detects corruption. It does not establish trust. The map contains no feature arguments or executable instructions. A clean rebuild from standalone text starts a fresh native history. Retain the map if external data depends on existing native IDs.

Mapping happens before each command creates its feature. Changing a parameter keeps its consumers' IDs. Independent features may move in the timeline without changing their native IDs or dimension names. An explicit rename transfers the original ID, and renaming back can reclaim an earlier spelling of that same feature. Deleting a feature retires its ID and name. The evaluator refuses changed operation kinds and ambiguous remove-plus-add edits. After a deliberate manual rename, use `rebind` to declare the old and new names. A replacement made in one unobserved edit with the same name and operation is indistinguishable from changing the existing feature. To express replacement, commit the deletion first and use a fresh name.

These guarantees cover features and generated dimensions in the supported native part subset. A split or merged face still needs independent topology resolution. Freezing a body explicitly starts a new history. External documents that use the old topology need review.

### Target behavior for generated geometry

A native operation can expand into helper features. Record `(owner, role, element key)` for each. A pattern member is identified by its owning feature and declared station key. In the initial linear profile slots are numbered from the first station in declaration order. Changing the count moves the positions of surviving slots. If an edit removes a referenced slot, surface the broken dependency. Never reinterpret a deleted slot as its nearest neighbor. A change to the ordering policy needs an explicit mapping. A face reference adds the occurrence path and verified native lineage. A split needs a set-valued selector or a unique disambiguator.

1. Read source, dependencies, settings and capability versions into an immutable snapshot. Assign a revision for conflict detection and a separate semantic digest for reuse. Include source spellings in the revision. Exclude comments from the semantic digest only if proven irrelevant.
2. Parse and type-check. Keep diagnostics for the draft. An invalid draft never replaces the last good model or permits exporting that older model under the draft revision.
3. Resolve imports, references and profiles. Detect dependency cycles with the full path. Rebuild changed nodes and downstream dependents in stable document order. Key caches by upstream results, canonical values, kernel stamp, operation versions, tolerances and configuration. A comment move refreshes diagnostics and source ranges.
4. Evaluate in a scratch document. On a failed feature, mark its descendants blocked. Show independent diagnostics. A partial result can be inspected as a preview only.
5. Measure the completed candidate and re-evaluate affected requirements. A failed requirement is valid work in progress. A missing or stale measurement cannot clear a release gate.
6. Commit only against the same snapshot. A request requiring verified release must refuse a failing or indeterminate candidate. On cancellation, an intervening edit or a failed native transaction discard the candidate and its temporary handles. Every successful editing command is one undo unit.

## Choosing an edit

Changing a driver modifies all its consumers. A tracked direct change appends a face operation and leaves the driver alone. A history-free change applies a face operation to a frozen base in a private session, validates the result and commits a new frozen base. This last choice keeps the previous revision available for undo. A user can switch back to tracked editing by appending an operation after a base.

Collapse is explicit. The native prototype keeps the old source in the original revision, validates the new native records by reopening them, and pins their content digest in the new source file. It carries over checks and refuses a collapse if an expression would lose its binding. A saved native model is a derived copy. Bringing an edited copy back into the source requires an explicit comparison and a successful rebuild.

## Editing from the viewport

A pick resolves to an occurrence, feature, generated member, output role and editable control. The compiler supports a finite set of edits per control. It does not infer a general inverse for an arbitrary equation.

| Gesture or request | Proposed rewrite | Must remain true |
|---|---|---|
| Edit a literal parameter | Patch its numeric substring, retaining the unit and surrounding trivia | Every coupled consumer updates. Explicit unit changes convert the whole quantity. |
| Change a derived dimension | Show the upstream parameters and offer the applicable driver or a local expression edit | Never replace an equation with its current value without consent. |
| Move a linear pattern by Δu | Change `center.u` or its sole driving parameter | Count, pitch and member identity stay fixed. |
| Pull the spacing handle | Change pitch while holding the center | Refuse nonpositive pitch. Show all changed members. |
| Select one repeated hole | Offer pattern controls. A local override requires a named member and a supported override | A single-hole drag cannot quietly turn into a whole-row edit. |
| Drag an independently listed point | Change that point only | Other point expressions and keys remain unchanged. |
| Drag a formula-generated point | Expose only declared controls or return `NO_INVERSE` | The generator remains intact. |
| Change a shared parameter through one occurrence | Show the affected set and distinguish a shared edit from a local override | No accidental change to another component. |
| Delete or reorder a feature | Verify dependent selections and identities first | Refuse an implicit retarget or a forward reference. |
| Add a native feature without syntax coverage | Keep the proposal separate and explain the missing capability | No silently dropped native state on the next save. |

A transaction records the expected source revision, target key and role, affected paths, text edits and expected geometric postconditions. Apply nonoverlapping patches to immutable text, reparse and rebuild. Verify the requested change, protected relationships, dependent references, unrelated bodies and affected requirements. A geometrically identical preview can still be wrong if it destroys a dependency. Display a conflict when several valid changes have different downstream effects.

Each operation declares its inverse choices. A literal change may be exact. A change to an expression may introduce a visible offset. A shared, constrained or nonlinear expression can require a choice. If there is no justified edit, keep the current design and return the reason. Undo restores the previous bytes and generation of the design. Undo after an external edit checks the expected revision first.

## Concurrent authors

An editor shows the applied revision and, where different, the pending draft. On external replacement, resolve the new snapshot including imports and debounce partial writes. Never auto-format files during watch. Accept a complete incoming revision when no local draft conflicts. Otherwise perform a three-way comparison by stable feature and field. A disjoint edit still requires a fresh build. Surface divergent edits to one field, delete-versus-edit conflicts and dependency changes.

For file output, keep the expected old bytes, acquire the project's write coordination mechanism, verify the inputs again, stage changes beside the targets and replace atomically where supported. A rename alone cannot guarantee compare-and-swap against an unrelated editor. Detect lost races and preserve both versions for recovery. Use a journal and recoverable old contents for multi-file writes. A failing transaction must not leave the opened session pointing at mixed revisions. Read-only build and check commands never write into source files.

## Package transition

The [version 2 prototype](../design-container.md#partdown-source-packages-version-2) implements an opt-in subset of the source package stage. It accepts linked source and Interspace pins. General migration, signing, arbitrary assets and default adoption remain open.

The [existing format](../design-container.md) uses `container.json` and `document.json` plus content-addressed blobs. A legacy JSON design and a packaged file both remain readable. The [existing extensions](../book/src/guide/files.md) continue to identify SolidCraft documents.

| Stage | Authority and behavior |
|---|---|
| Standalone | Open `.solid` as text. The new evaluator makes a transient native design. An explicit native export is a separate file. Legacy saves are unchanged. |
| Comparison | Convert a copy into source and compare both cold builds. Keep the old document canonical in old containers. Never accept divergence silently. |
| Source package | In a separately versioned container, require `document.part` as the Partdown 3 root. Keep the small container manifest, imported blobs, linked source entries and optional verified caches. Old readers must detect the unsupported version. |
| Default | Consider a change only after corpus parity, cold replay, downgrade, recovery, versioning and release review. Unsupported models remain in the old format. |

Use a new container version and declare the source root, language major, required profile versions, asset digests and encoding. Enforce total expanded size, count, recursion, duplicate path, traversal, link and digest checks before adoption. Readers never execute embedded scripts. Migrations run on copies. Preserve an unchanged original on any failed conversion. Cache misses and invalid caches trigger rebuild, never a source overwrite.

Compare the graph, parameters, constraints, B-rep topology and selections, bodies, material assignments, transformations, drawings, external links, blobs, properties, configuration behavior, requirement results and retained metadata. Reopen with empty caches, perturb each driving parameter in range, inspect the affected subgraph and undo. A matching volume alone cannot qualify a model for migration.
