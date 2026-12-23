# Authoring kernel features and queries

**Design proposal.** The parser recognizes typed feature and query headers. It preserves the bodies as unsupported source. The registration API, procedure semantics and job runner remain proposals. The Rust entry points linked here exist today. A first implementation can ship typed native calls before accepting user definitions. A reader that lacks the extension must identify it and stop before changing the design.

## A reusable operation

Suppose several fixtures need the same through bore near the left end of a blank. The designer wants to edit the diameter on each instance, reference the bore wall downstream and fix the recipe once. A feature can encapsulate the construction. A separate query can check an assumption about incoming stock without creating a body.

```solidscript
solidscript 1

feature bored_blank(span: Length, diameter: Length) -> Body {
  control span in 36mm..600mm
  control diameter in 2mm..12mm
  blank = kernel.box(point(0mm, 0mm, 0mm), point(span, 36mm, 8mm))
  tool = kernel.cylinder(point(18mm, 18mm, -1mm), Z, diameter / 2, 10mm)
  cut = kernel.subtract(blank, tool)
  lineage result = cut
  lineage bore_wall = cut.from(tool.side)
  return cut
}

query six_faces(body: Body) -> Bool {
  return kernel.face_count(body) == 6
}

part BoreFixture {
  param span = 120mm
  param bore = 8mm
  @id(10) plate = bored_blank(span, bore)
}
```

The tool extends 1 mm past both ends of the cut. Only the plate survives. The two closed ranges constrain every call, including programmatic edits. The inspector can trace the diameter back to `bore`. Editing a binding shared by three instances should show all three affected instances before commit. To change just one, replace its argument with a local value in the proposed edit.

The lineage clauses assign stable roles to the resulting body and to the single descendant of the tool's cylindrical side. They are claims the evaluator must verify against operation history. If the backend cannot identify the side or trace its descendant, refuse the binding. A face count alone cannot prove that the stock is rectangular. Use `six_faces` only where counting faces is the actual requirement.

## What becomes callable

SolidCraft's [command engine](../book/src/dev/commands.md) registers user actions through `CommandSpec` and executes them through `Session::execute`. The [generated command inventory](../features.md) includes actions that depend on interactive state. Publishing a command there grants no permission to call it during a rebuild.

Add a separate catalog compiled into Rust, shared by the checker and document evaluator below the engine layer. Expose its metadata through a read-only engine command. Each reviewed entry needs the following information.

| Field | What the evaluator checks |
| --- | --- |
| Stable name and semantic version | Exact signature, required capabilities and supported document versions |
| Inputs | Dimensions, finite ranges, coordinate frame, reference kinds and cardinality |
| Outputs | Typed values, named body and topology roles, provenance rules and empty-result policy |
| Effects | Read-only query or construction confined to scratch storage |
| Execution | Typed Rust handler, cost estimate, limits, cancellation points and refusal codes |

Generate signatures, documentation and conformance cases from these descriptors. Reject duplicate keys at build time. Resolve calls statically to a closed set of typed operations. No string dispatch to arbitrary commands, runtime library loading, raw pointers or FFI from source. Adding a geometric primitive requires a reviewed Rust change. Combining registered operations into another feature requires only a checked definition.

Start with these [modelling functions](../../crates/kernel/src/modelling.rs). Lower the box to `box_solid`, the tool to `cylinder` and subtraction to `boolean` with the difference operation. An empty result cannot satisfy `Body`. Implement the count through [`Query::of` and `face_count`](../../crates/kernel/src/query.rs). Check support for the required history separately from support for constructing the solid.

Keep the [kernel boundary](../design/kernel-layer.md) intact. The evaluator binds arguments and sequences declared steps through the router in `crates/kernel`. The adapter in `crates/kernel-solidcore` implements the kernel interface. Reusable native geometric workflows belong in `solidcore-ops`, and measurements on bodies belong in the kernel under [solidcore's layer rules](../../solidcore/docs/layers.md). Never derive a modelling decision from a display mesh.

## Repeatable procedures

Compile a definition once to a typed graph with source locations. Resolve every input from an argument, a constant or an earlier expression. Reject implicit selection, current camera, ambient settings, clock, randomness, file access and network access. A query may call only pure expressions and queries. Record the input references behind each result so that a requirement depending on a measurement follows the body that supplied it.

Begin with acyclic calls and straight-line bodies. For repeated work, add bounded iteration over explicitly keyed inputs. For example, a drilling procedure could take a list of stations with persistent keys and apply a cut at each in declared order. Reject duplicate keys and excessive counts before construction. Derive each cut's identity from the instance, local operation role and station key. Changing order can change geometry, so rebuild the affected sequence while preserving the station identities. Never use backend enumeration order to choose among candidates.

## Rebuild, ownership and replay

1. **Plan.** An engine command validates the source and expected document revision using [command schemas](../book/src/dev/schemas.md). Expand dependencies, detect cycles and estimate total work across nested calls. Enforce limits on graph size, depth, iterations, kernel calls, scratch memory and produced topology. Reject oversized plans before acquiring bodies.
2. **Evaluate.** Borrow immutable body and entity references under a lease tied to one document revision and scratch transaction. Validate the owner, generation and kind on use. Give each construction a fresh scratch result. Check cancellation between calls and inside long operations where supported. If an opaque call finishes after cancellation, discard its result. Charge actual allocations and outputs as execution proceeds.
3. **Resolve.** Compose the history of each operation along the graph. Bind downstream references to the instance ID, declared role and persistent naming information. Report a lost or ambiguous single-face role with its source location and candidate count. Never silently choose the first face. Include captured arguments and named outputs in the [document reference walk](../../crates/doc/src/feature_refs.rs) so copy, paste and remap update all affected references.
4. **Commit.** Recheck the revision and all required assertions. Publish one undoable edit with the validated results. On conflict, refusal, budget exhaustion or cancellation, release all leases and scratch storage and retain the previous document. Preview always discards its transaction. No lease can be saved or passed to a job.

For a persistent custom feature, add a versioned document representation with a pending format migration. Store the checked definition's source, semantic digest, pinned dependencies, argument bindings and role mapping. Revalidate on load. Integrate these dependencies with [incremental timeline evaluation](../../crates/doc/src/lib.rs). Changing a definition invalidates its instances and their dependents. A missing version blocks evaluation until an explicit migration. Treat cached bodies as disposable. Replay from the saved definitions and timeline without a running editor, remote service or implicit package download.

## External work requires an explicit job

Reserve `job` for host orchestration. For example, a release job could evaluate three named spans in isolated documents, require every check to pass and stage three STEP files. A user or automation explicitly invokes a registered engine command with a pinned revision, variant table and permitted destination. Show the planned paths and overwrite policy before execution. Opening, previewing, rebuilding and undoing the model never invoke the job.

Record the inputs, version, artifact digests and per-item outcomes in a run manifest. Stage writes before publication. If the destination cannot publish atomically, report any completed writes and retry only verified missing items. A job result can enter a design through an explicit import with captured content and digest. Live external state cannot determine replay.

## Acceptance tests

- Build the example with 8 mm diameter. Check volume against `34560 − 128π` mm³ within the declared kernel tolerance. Verify the named wall is cylindrical with radius 4 mm. Check the query on the uncut box and verify it leaves the timeline unchanged.
- Edit the diameter to 10 mm. Verify a downstream wall reference survives rebuild, undo, redo and cold replay. Paste a copy, remap its references and edit it independently. Force a split wall and verify the single-face binding fails.
- Reject a time value for diameter, a nonfinite argument, a recursive definition, a construction inside a query and an unavailable operation version. Verify diagnostics include the call and definition locations.
- Race a revision change against preview, reuse an expired lease, exceed the nested work budget and cancel during subtraction. Assert zero committed changes and no retained scratch bodies.
- Run the same variant job twice, inject a failed write and recover using its manifest. Verify ordinary document replay performs zero writes.
