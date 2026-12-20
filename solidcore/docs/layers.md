<!-- SPDX-License-Identifier: Apache-2.0 -->

# Layers: one job, one place

This page is the rule set for solidcore's crates and for the applications built on them. Every job lives in exactly one layer. **Two implementations of one job are a bug.** A
layer that needs another layer's job calls that layer; it never carries its own copy.

## 1. The layers

![One operation through the layers: (1) the app sends ops the intent; (2) ops passes the body to convert; (3) convert hands it to the kernel as a B-rep; (4) the kernel returns the new body to convert as a B-rep; (5) convert returns it to ops as a record; (6) ops returns the result or refusal to the app; (7) the app requests a mesh from tess; (8) tess returns the mesh to draw.](layers/layers.svg)

*Above the dashed line is the app, below it is solidcore. The app crosses the line only through ops (the intent, and its result or refusal) and tess (a mesh request, and the mesh to draw). Inside solidcore, the kernel does every computation on bodies, curves and surfaces, and works only on B-reps; convert turns the record into a B-rep and the result back into a record.*


| Layer | Crate | Its job | Examples | Never in it |
|---|---|---|---|---|
| Kernel | `solidcore`, a facade over `solidcore-kernel` | Bodies, curves and surfaces, and every computation on them: build, evaluate, measure, intersect, fit | **build:** skin, sweep, blend, fillet, offset, booleans, trim, sew, curves and surfaces from control points and knots; **evaluate:** points, derivatives, normals, curvature, frames, normal sections, projection; **measure:** distance, angle, area, volume, mass properties, continuity across an edge (gap, normal angle, curvature difference); **intersect:** curve/surface, surface/surface, ray/body; **fit:** knot insertion and removal, degree elevation, Greville, interpolation, approximation, constrained fits (an edge row matched to a target at G0/G1/G2); **check** | anything app-specific: defaults, command shapes, UI, and a feature's own maths (below) |
| Values | `cad-values` | solidcore's plain values, which any application may name: `Vec2`, `Vec3`, `Plane`, `Seg2`, `Loop2`, `Region2`, `CurveAccuracy` (the record re-exports them under its own paths). It keeps its `cad-` name because about 2,500 application references name it | points, sketch planes, profiles; serde | any maths; any kernel or record type |
| Mesh | `cad-mesh` | The display mesh a kernel hands its applications: `Mesh` (positions, normals, triangles and their faces, edge polylines and their display flags) and `MeshBufferLimits`, and the display plan a GPU evaluates as data a viewport reads: `FacePlan`, `PoleNode`, `PoleRule` and the `DisplayPlan` trait with its borrowed `PlanSurface`/`PlanCurve` views (tess re-exports the types under its own paths and implements the trait for its `TessPlan`) | the mesh and plan to draw; serde | any maths; any kernel or record type |
| Open maths | `solidcore-numerics`, `solidcore-nurbs`, `solidcore-geom` (planned cut; `cad-geom` folds into it) | The kernel-free maths on plain numbers and `cad-values`' types, which the kernel runs and any application may call directly: scalars and certified intervals with outward rounding, `next_up`/`next_down`, dual numbers, small linear algebra and eigen systems (numerics); vectors, affine maps, frames, placements, the sketch solver's constraint residuals, ray frames, closed-mesh mass and a triangle mesh's display levels of detail (geom); the B-spline basis and span search, knot insertion and cuts, spline spaces, fits and interpolation, Bernstein forms and rim gap bounds (nurbs) | one implementation of each piece of maths, for the kernel and every application | a body, topology, the record or the kernel's error; anything that reads a body's curves or surfaces |
| Failure | `solidcore-failure` | The plain data of a failure, shared by the kernel, ops and the applications' kernel interface | `ErrorKind` (the stable kinds, with the registry of their codes), `Response`, `Fit` with `FitMeasure`, `Bound` and the blend's `FitKind`, `Remedy` with `InputChange`, `FailureCode` with `ErrorClass`, and the typed refusals applications read by their variants with their words (`DatumRefusal`, `DomeRefusal`; `cad-refusals` folds in here) | any maths; any kernel or record type |
| Weld values | `solidcore-weld-values` | A weld bead operation's plain values applications name without a kernel: `Size`, `End`, `Run`, `Placed`, `Meet`, `Between`, `CutShort` and `MeetRead`; ops re-exports them under its `bead` paths | the values asked for and read back | any maths; any kernel or record type; running the operation (ops' job) |
| Record | `solidcore-record` | Geometry as data | `Brep`, `Surface`, `Curve`; serde; structural validation (counts, indices, finite numbers); the neutral STEP model and its parser | any maths |
| Convert | `solidcore-convert` | The one record ↔ kernel conversion, used by ops and tess | record `Surface`, `Curve`, `Curve2`, `Frame`, `Plane`, `Vec3` to the kernel's values and back, field by field | any maths |
| Ops | `solidcore-ops` | The modelling API both apps call: every workflow operation as a sequence of kernel calls, converting through `solidcore-convert` | the align command (picks the edges and the order, calls the kernel's constrained fit); the edge-continuity check (picks sample parameters and tolerances, calls the kernel's continuity measure, compares and reports); CV-curve editing (defaults, calls the kernel's constructor); comb values (calls curvature and normal, scales for display); importing a file (parses into the record, then calls the kernel to build, sew and heal) | any geometric quantity computed itself (see below) |
| Tess | `solidcore-tess` | Geometry made drawable | display meshes; isoparm and curve polylines | modelling or measurement decisions |
| Apps | the applications built on solidcore (SolidCraft and others) | State, mapping input to commands, and each feature's own math | document, selection, command ids, settings, construction history and replay; their own interface and drawing crates, which are not solidcore's; feature crates (`crates/feature-*`: a cam's parameters, a sheet-metal part's bend table, which edges get a weld), which choose and sequence the kernel's operations | any geometry maths, in any application crate: it is the kernel's or an open maths crate's |

### Kernel operations, not features

solidcore is a general kernel, usable by any CAD application the way OCCT is: B-rep, curves and surfaces, evaluation and measurement, intersections, booleans, blends, offsets, sweeps and lofts, sewing and healing, tessellation, exchange. Only kernel operations go in it. Before adding a job, ask: **would any CAD app need this operation, or is it one application's feature?**

- **Kernel operation:** any CAD app would call it. It goes in the layer this page names. B-spline and NURBS curves and surfaces are kernel, including the fitting and evaluation of sketch splines; a shaft spline (the toothed shaft and its hub) is a feature.
- **A feature's choices:** what serves one application's feature and computes nothing from coordinates stays in that application, in a crate named for the feature: its parameters, tables (gear and thread tables, bend allowances), defaults, which faces or edges it works on, weld symbol marks as annotation data, and the order of its calls.
- **A feature's geometry:** anything a feature computes from coordinates (a cam profile from its follower law, dogbone reliefs, shaft spline teeth, a sheet-metal flat pattern, a tube cope's template, a Forms cage's subdivision, Match and pipe networks) is computed in solidcore. Where an operation any CAD app could use fits, it is that operation; otherwise it is a kernel operation named for what it builds. Plain maths on numbers and values goes in the open maths crates (§1, "Open maths"). (Owner, 2026-12-07: geometry maths lives in solidcore, in every application crate.)

There is one maths library, and it is solidcore's. An application takes its plain values from `cad-values`, calls the open maths crates (`solidcore-numerics`, `solidcore-geom`, `solidcore-nurbs`) directly for maths on plain numbers, and asks a kernel for work on bodies, curves and surfaces through its kernel interface (SolidCraft's `kernel-api`), which the adapter implements for this kernel. An application keeps no maths crate of its own: SolidCraft's `crates/math` and the maths in its `crates/geom` move into the open maths crates or the kernel, one job per pull request. The open maths crates hold no body, no topology and no kernel error, so a different kernel behind the interface needs nothing from solidcore but them, and a build with no kernel still has them.

### The line between kernel and ops

**The kernel computes on bodies, curves and surfaces; ops decides and sequences.** A geometric quantity of a body is anything computed from its curves, surfaces or topology: a point on it, a normal, a length, an area, a curvature, an intersection, a new curve or surface, or a solve against them. It is computed in the kernel, never in ops. Maths on plain values (numbers, 2D loops, frames) is the open maths crates' ("Kernel operations, not features").

Ops may:
- choose: which entities, which parameters and sample positions, which defaults;
- sequence kernel calls and pass their results on;
- convert between the record and the kernel;
- compare numbers the kernel returned with tolerances, and report;
- scale a returned number for display.

Ops may not compute a geometric quantity of a body itself, however simple. No dot or cross product, no normalising, no square root or trigonometry on coordinates, no linear solve, no derivative formula. When a workflow needs one the kernel lacks, it becomes a kernel primitive with its own tests, and ops calls it.

The three tests:
- **Kernel:** it computes on a body, its curves or its surfaces, and any client could use it.
- **Ops:** it is a recipe of kernel calls that serves a modelling workflow, with no geometric quantity of its own.
- **Open maths crate:** it is maths on plain numbers or values, with no body, topology or record, that the kernel or an application needs.
- **Feature crate:** it is one application feature's choices, with no maths of its own; it calls the open maths crates for plain maths and the kernel for any operation on bodies, curves or surfaces through the application's kernel interface.

A job in both rows is a mistake: a primitive has one name, in the kernel. An ops operation built on it is named for its workflow (the align command, not "align"), never as a second version of the primitive.

### Primitives the kernel gains from the move

These are computed today in an app or in ops-shaped code. Each becomes a kernel primitive before its caller moves:
- **A constrained fit:** an edge row of a surface matched to a target edge at G0, G1 or G2. Its internals: the solve at the Greville parameters, rows moved along the target normal, the clamped end-derivative formulas.
- **A continuity measure across an edge** at given parameters: the gap, the normal angle and the curvature difference.
- **Ray/body intersection** for picking (SolidCraft's pickers).
- **Classification of a face's surface for offsetting, distances, and sheet-metal bounds** (SolidCraft's `crates/kernel`), each where it is a computation and not a recipe.
- **Evaluation and exact NURBS forms of analytic surfaces** (SolidCraft's record, `solidcraft_geom::brep::{eval, form}`).

## 2. Meshing and Importers

- **Meshing is solidcore's.** There is one mesher, `solidcore-tess`, and it is SolidCraft's tess. That tess meshes every face in its own (u, v): structured grids, Coons blends and cut grids first, with constrained Delaunay plus refinement as the general fallback. Its ideas (grid lines sized from the second-derivative control points, refinement checked at edge and diagonal midpoints, row-at-a-time evaluation, the `deviation` measure) are taken into `solidcore-tess` only where they measure better than its own grid paths on the same faces. Then the crate is deleted. A comparison against SMLib's tessellator doesn't decide this, because SMLib's is constrained Delaunay only.
- **Importers are solidcore's.** There is one STEP implementation. Its plain-data model is in `solidcore-record`, and building bodies from it is in `solidcore-ops`. SolidCraft's `crates/step` and solidcore's `step-*` crates merge into it; the others are deleted. Every other importer (IGES, STL and so on) follows the same split.
- **Surface/surface intersection is solidcore's.** There is one implementation, in the kernel. solidcore's `intersect` module and the `ssi` crate (with its `solidcore-ssi` bridge) merge into it; the other is deleted.

Which copy survives in each merge is decided per job, from measurements: the rig and the SSI corpus. The decision is recorded on the job's tracking issue.

## 3. Dependencies

Allowed edges between workspace crates (`layers.toml`, checked by `cargo xtask layers`):

```
cad-values           -> (none: serde only)
cad-mesh             -> cad-values (serde, no geometry crate)
solidcore-failure    -> (none; thiserror only)
solidcore-weld-values -> (none)
solidcore-numerics   -> cad-values
solidcore-base       -> solidcore-numerics, solidcore-failure, cad-values
solidcore-geom       -> solidcore-numerics, cad-values
solidcore-nurbs      -> solidcore-numerics, solidcore-geom, cad-values, solidcore-par (a large banded solve shared over threads)
solidcore-geometry   -> the crates below it
solidcore-intersect  -> the crates below it
solidcore-brep       -> the crates below it
solidcore-sweep, -blend, -offset, -deform, -forms, -faceted, -hlr, -develop, -threads, -local -> the crates below them
solidcore-record     -> cad-values (no geometry crate)
solidcore            -> the kernel's own crates (re-exports only, no code)
solidcore-convert    -> solidcore, solidcore-record
solidcore-ops        -> solidcore, solidcore-record, solidcore-convert, solidcore-failure, the open maths crates, solidcore-weld-values
solidcore-tess       -> solidcore, solidcore-record, solidcore-convert, cad-mesh
app adapter          -> any crate of this tree (SolidCraft's crates/kernel-solidcore and crates/smlib)
other app crates     -> cad-values, cad-mesh, the open maths crates; a kernel through the application's kernel interface
```

- **`solidcore` is the kernel's one public crate for modelling.** It holds no code: it re-exports the kernel's own crates, so every `solidcore::<module>::…` path names the same item wherever the module lives. Behind it, the open maths crates (`solidcore-numerics`, `solidcore-geom`, `solidcore-nurbs`) may be named by anyone; the other crates behind it are named only by `solidcore`, the kernel's own crates and an application's adapter.
- **Inside the kernel, a crate depends only on crates below it.** Its code is cut into as many layered crates as it will go (owner, 2026-12-07: smaller crates give smaller test surfaces and bugs that are easier to trace): `solidcore-numerics` (today `next_up`/`next_down` and `powi`, which `solidcore-nurbs` re-exports and the facade re-exports as `solidcore::numerics`), `solidcore-nurbs` (the B-spline maths, `cad-nurbs` until it took this name), `solidcore-sweep`, `solidcore-blend`, `solidcore-offset`, `solidcore-deform`, `solidcore-forms`, `solidcore-faceted`, `solidcore-hlr`, `solidcore-develop`, `solidcore-threads` and `solidcore-local` are cut, and `solidcore-kernel` holds what is not cut yet. `layers.toml` gives every crate its layer and assigns each module still in `solidcore-kernel` to the crate it will be cut into (numerics, base, geom, nurbs, geometry, intersect, brep, from the bottom). A reference from one of those modules up to a module of a higher layer is listed in `scripts/ci/layer-violations.tsv`; the list only shrinks, and a crate is cut once no row points into it. Each cut moves code and changes no logic; its gate is the corpus identical.
- **Splitting modules within a layer keeps the crate graph unchanged.** Splitting a large file into `<parent>.rs` and `<parent>/<child>.rs` inside its owning crate adds no workspace crate or dependency edge; keep stable public paths re-exported from `<parent>.rs` and never place code in the `solidcore` facade (`crates/solidcore/src/`). Inside `solidcore-kernel`, when `<parent>` matches a prefix in `layers.toml` `[modules]`, new submodules inherit that planned crate by longest prefix (modules with no matching `[modules]` prefix are skipped by the scanner, so check `[modules]` first), and `scripts/ci/layer-violations.tsv` tracks grandfathered upward references per file path, so new submodules must stay layer-clean instead of carrying ratcheted upward references into a new file. `cargo xtask layers` skips out-of-line `#[cfg(test)] mod <name>;` (and `#[cfg(all(test, ...))] mod <name>;`) declarations only when the file sits at the declared default path under `src/` (not redirected elsewhere by `#[path]`), any file named `tests.rs`, `*_tests.rs` or `test_*.rs` (which also applies under `#[path]`), and everything in a file after its first inline `#[cfg(test)]` block (so put inline test modules last in a file); crate `dev-dependencies` may stay at the crate's own layer while normal and build dependencies must go strictly downward. Adding a new workspace crate requires registering it in `layers.toml` (`[layers]`, and `[facade] behind` when behind the facade). See `docs/agent-style.md` for module layout and area test binary registration (`autotests = false`).
- **A feature crate** (SolidCraft's `crates/feature-*`) holds one feature's choices and no maths. When a feature needs geometry, it calls the open maths crates for plain maths, or a kernel operation through the kernel interface. When the interface lacks the operation, it is added as a pair: an entry in the kernel interface and its implementation in the adapter over the kernel's own. Laying a developable surface flat with proved bounds is such an operation (`solidcore::develop`); what a sheet metal part is made of is the feature's.

- **`cad-values` is solidcore's value crate.** It depends on nothing here and computes nothing, and any application may name it. It keeps its `cad-` name: renaming it would touch about 2,500 references in more than 1,000 application files for no change in what it holds.
- **`cad-mesh` is solidcore's display data.** It depends only on `cad-values` (and serde), and tess re-exports its `Mesh`, so the mesh tess builds and the mesh an app draws are one type. The same holds for the display plan: an app reads tess's `TessPlan` through `cad_mesh::DisplayPlan`, its surfaces borrowed, with no copy.
- **The open maths crates are kernel-free, and compute.** `solidcore-numerics`, `solidcore-geom` and `solidcore-nurbs` hold maths on plain numbers and `cad-values`' types, and depend on nothing above them but `cad-values` (and `cad-mesh`, the display mesh a level of detail is smoothed into): no body, topology, record or kernel error. The kernel calls them, and so may any application, so there is one implementation of each piece of maths. Transcendental functions on model values go through their `det` module (today `cad_geom::det`) in every crate, the application's included; only display-only code uses `std` for them. `cad-geom` and `solidcore-nurbs` fold into them (no re-export crate is kept): `solidcore-nurbs` becomes `solidcore-nurbs`, and `cad-geom` splits into `solidcore-numerics` (the certified interval, `next_up`/`next_down`, dual numbers, the eigen solve) and `solidcore-geom` (affine maps, frames, placements, constraint residuals, the ray frame, closed-mesh mass, mesh levels of detail).
- **`cad-refusals` folds into `solidcore-failure`.** The typed refusals an application reads by their variants sit beside `ErrorKind`; ops and the kernel map the kernel's own failures onto them, and an application's kernel interface names them without naming the kernel.
- **An application's adapter may name any crate of this tree.** It does not have to go through `solidcore-ops` or the facade. Every other application crate names only `cad-values`, `cad-mesh` and the open maths crates, and reaches modelling through its kernel interface. A number an app needs from a body (a distance, an area, a nearest face) is a kernel operation, through that interface.
- **The kernel depends on no other layer.** Record ↔ kernel conversion is `solidcore-convert`'s job, so the kernel never sees the record.
- **Tess calls the kernel's evaluator.** Its own fast evaluator is allowed only if it is private, display-only, and never reachable from ops or the apps. A display mesh never decides anything a model depends on.

## 4. What each rule is enforced by

| Rule | Check |
|---|---|
| The dependency edges in §3; consumers name only `solidcore` and the open maths crates, and an application's adapter any crate | `cargo xtask layers`, from `cargo metadata` and `layers.toml` |
| No new upward reference between the kernel's modules that are not cut into crates yet | `cargo xtask layers`: `scripts/ci/layer-violations.tsv` only shrinks |
| `solidcore` holds only re-exports | `cargo xtask layers` |
| The neutral values, mesh and refusals, the record, the conversion and ops compute no geometric quantity | clippy `disallowed-methods` in `cad-values`, `cad-mesh`, `solidcore-failure`, `solidcore-weld-values`, `solidcore-record`, `solidcore-convert` and `solidcore-ops`: `f64::{sqrt, cbrt, hypot, sin, cos, tan, asin, acos, atan, atan2, powi, powf, exp, ln, mul_add}`, and the kernel's vector and matrix methods (`dot`, `cross`, `normalize`, `length`, `transform`, …). None of them depends on a maths crate. Comparing a returned number with a tolerance, and scaling it for display, stay allowed |
| Apps compute no geometry, in any crate | `cargo xtask app-geometry` in each app, over every crate of the application (feature crates, its sketch and maths crates included), found from `cargo metadata` and not from a hand list. It finds geometry by what is computed: vector maths whoever defines the helper, component arithmetic on coordinates (`a.x * b.x + a.y * b.y`), square roots, `hypot` and inverse trigonometry on them. Its ledger of the remaining sites only shrinks: a site moved to another crate is a new site, and a listed site that gains an operation fails like a new one. Each refactor PR deletes its lines |
| Transcendental functions on model values go through `det`, in every crate | clippy `disallowed-methods` for the `f64`/`f32` transcendentals in the application's root `clippy.toml` too, with `disallowed_methods = "deny"` in its workspace lints, display-only crates exempt, and a per-crate count that only falls until the existing calls are moved |
| No application copies solidcore's maths | an xtask check that fails when an application crate defines a function or type with the name of a public maths item of this tree (`closest_on_triangle`, `line_plane_point`, `best_fit_plane`, `Ivl`, `Rigid2`, …) |
| Display meshes decide nothing | SolidCraft's existing `cargo xtask mesh-decisions`, kept until the apps compute no geometry at all |
| One implementation per job | `docs/jobs.toml`: each job names its one crate and module. `cargo xtask jobs` fails when a job's public entry point is defined anywhere else |

## 5. How the refactor proceeds

- **One job per pull request.** Move the job to its layer, switch every caller, and **delete the old copy in the same pull request**. No period with two copies, no flag choosing between them, no compatibility shim.
- **Tests move with the code,** into the layer's own test files. The job's rig cases must give the same results before and after: same counts, same values to their tolerances. The PR shows the run.
- **Shrink the ledgers.** Each PR deletes its lines from `xtask/app-geometry.txt` (and `mesh-decisions.txt` where it applies). A PR that adds a line is refused.
- **Claim the job** on its tracking issue before starting, and name the copy that survives with its measurement.
- **Contributors do the moves.** The maintainers decide which copy survives, review, and merge.

## 6. Order

1. `solidcore-record`, data only: SolidCraft's `solidcraft_geom::brep` without its evaluator and NURBS-form construction, which move into the kernel.
2. `solidcore-tess`: the one mesher.
3. The kernel's new primitives (§1, "Primitives the kernel gains"), each with its tests. Then `solidcore-ops` gets the workflows rebuilt on those primitives:
   - SolidCraft's: tangent chains (the walk is ops; the tangency angle at each vertex is the kernel's measure), the offset and shell recipes, and pickers;
   - the surface-modelling workflows: the skin, align and continuity-check commands, CV-curve editing, and combs.
4. The intersection merge in the kernel.
5. The STEP merge across record and ops.
6. The apps' remaining geometry, line by line from `app-geometry.txt`, until the list is empty and `mesh-decisions` can retire.
