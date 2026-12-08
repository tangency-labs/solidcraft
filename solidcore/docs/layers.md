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
| Neutral values | `cad-values` | Plain values no kernel owns: `Vec2`, `Vec3`, `Plane`, `Seg2`, `Loop2`, `Region2`, `CurveAccuracy` (the record re-exports them under its own paths) | points, sketch planes, profiles; serde | any maths; any kernel or record type |
| Neutral mesh | `cad-mesh` | The display mesh a kernel hands its applications: `Mesh` (positions, normals, triangles and their faces, edge polylines and their display flags) and `MeshBufferLimits`, and the display plan a GPU evaluates as data a viewport reads: `FacePlan`, `PoleNode`, `PoleRule` and the `DisplayPlan` trait with its borrowed `PlanSurface`/`PlanCurve` views (tess re-exports the types under its own paths and implements the trait for its `TessPlan`) | the mesh and plan to draw; serde | any maths; any kernel or record type |
| Neutral placement maths | `cad-geom` | The placement maths kernels and applications share, on plain numbers: affine maps as the row-vector 4×4 matrix (compose, apply to a point, the linear part's determinant, translations) and points along a direction (solidcore's `Transform` and `Vec3` call it for these); the sketch solver's dual numbers and constraint residuals (`constraint`, re-exported as solidcore's `eval::constraint`); the certified interval with outward rounding and the ray-box tests a mesh pick uses (`interval`, re-exported as solidcore's `eval::ray_tensor::Interval`); proper orthonormal frames from two directions (`frame`, which solidcore's `geom::affine_fit` calls) and a symmetric 3×3 eigen system by Jacobi rotations (`eigen`, pinned to solidcore's `Matrix::eigen_system_jacobi`); a closed triangle mesh's volume, centroid and inertia (`mass`, re-exported as solidcore's `faceted_exchange::mesh::closed_mesh_mass_properties`); the watertight ray-triangle frame a mesh pick uses (`ray_frame`, re-exported as solidcore's `eval::forms_view_queries::RayFrame`) | placing and measuring along a frame the same way on both sides of a kernel interface, and without a kernel | any kernel or record type; anything that reads a body, curve or surface |
| Neutral refusals | `cad-refusals` | Typed refusals applications name without a kernel, with their words: `DatumRefusal` (a datum construction's) and `DomeRefusal` (a dome's); ops and the kernel re-export them under their own paths | the refusal and its words | any maths; any kernel or record type; mapping a kernel's failures onto them (the kernel's and ops' job) |
| Neutral maths | `cad-nurbs` | The plain-number spline maths kernels and applications share: the knot span at a parameter (with the domain-end rounding, `find_span`), the basis functions on it and their derivatives, a rational tensor's point (`tensor`), the ordered Cholesky and Schur solves of a spline fit (`ordered_solve`), clamped global interpolation, open and closed (`interpolation`), Boehm knot insertion and the exact cut of a spline to a piece of its domain (`knot_cut`), a spline's knots and weights reversed (`reversed_metadata`), the check that a knot vector is clamped (`clamped`), clamped spline spaces with confluent (Hermite) interpolation in them, their exact embedding in a larger space and the monotone cubic of a reparameterisation (`spline_space`), the Coons blend of compatible rational boundary rows, the guided fit's rational tensor basis and the height jets of linkage-curve continuity (`form_fill`), one local basis split by a knot, its Bernstein coefficients on a knot-free interval and the exact restriction of a rational tensor to a straight UV segment (`parameter_line`), the outward-rounded gap bound between two rational rims (`rim_coincidence`) and the one-ulp steps it rounds with (`next_up`, `next_down`), on plain knots and homogeneous controls (the kernel re-exports them under its own paths) | evaluating and comparing splines the same way on both sides of a kernel interface | any kernel or record type; anything that needs a body, a surface record or the kernel's error |
| Failure | `solidcore-failure` | The plain data of a failure, shared by the kernel, ops and the applications' kernel interface | `ErrorKind` (the stable kinds, with the registry of their codes), `Response` | any maths; any kernel or record type |
| Record | `solidcore-record` | Geometry as data | `Brep`, `Surface`, `Curve`; serde; structural validation (counts, indices, finite numbers); the neutral STEP model and its parser | any maths |
| Convert | `solidcore-convert` | The one record ↔ kernel conversion, used by ops and tess | record `Surface`, `Curve`, `Curve2`, `Frame`, `Plane`, `Vec3` to the kernel's values and back, field by field | any maths |
| Ops | `solidcore-ops` | The modelling API both apps call: every workflow operation as a sequence of kernel calls, converting through `solidcore-convert` | the align command (picks the edges and the order, calls the kernel's constrained fit); the edge-continuity check (picks sample parameters and tolerances, calls the kernel's continuity measure, compares and reports); CV-curve editing (defaults, calls the kernel's constructor); comb values (calls curvature and normal, scales for display); importing a file (parses into the record, then calls the kernel to build, sew and heal) | any geometric quantity computed itself (see below) |
| Tess | `solidcore-tess` | Geometry made drawable | display meshes; isoparm and curve polylines | modelling or measurement decisions |
| Apps | the applications built on solidcore (SolidCraft and others) | State, mapping input to commands, and each feature's own math | document, selection, command ids, settings, construction history and replay; their own interface and drawing crates, which are not solidcore's; feature crates (`crates/features-*`, `crates/feature-sheet-metal`, `crates/feature-mesh-fit`: a cam profile, a flat pattern, shaft spline teeth), which call the kernel's operations | a kernel operation; geometry computed in the document, the engine or the UI |

### Kernel operations, not features

solidcore is a general kernel, usable by any CAD application the way OCCT is: B-rep, curves and surfaces, evaluation and measurement, intersections, booleans, blends, offsets, sweeps and lofts, sewing and healing, tessellation, exchange. Only kernel operations go in it. Before adding a job, ask: **would any CAD app need this operation, or is it one application's feature?**

- **Kernel operation:** any CAD app would call it. It goes in the layer this page names. B-spline and NURBS curves and surfaces are kernel, including the fitting and evaluation of sketch splines; a shaft spline (the toothed shaft and its hub) is a feature.
- **Feature or product math:** it serves one application's feature, such as a cam profile, dogbone reliefs, weld symbol marks, shaft spline teeth, a sheet-metal flat pattern, or gear and thread tables. It stays in that application, in a crate named for the feature, and builds on the kernel's operations. It is not added to the kernel, ops, record, convert or tess, however much geometry it computes. When it needs an operation any CAD app would need and the kernel lacks it, that operation is added to the kernel and the feature calls it.

No feature maths is in this tree, and a feature crate depends on no crate of it. A feature takes its plain values from `cad-values`, does its own maths with its application's maths crate, and asks a kernel for work on bodies, curves and surfaces through the application's kernel interface (SolidCraft's `kernel-api`), which `solidcore-ops` implements for this kernel: feature, kernel interface, ops, kernel. The kernel's maths and the application's are two libraries: neither depends on the other, so a different kernel behind the interface needs none of the application's maths, and the application needs none of the kernel's.

### The line between kernel and ops

**The kernel computes on bodies, curves and surfaces; ops decides and sequences.** A geometric quantity of a body is anything computed from its curves, surfaces or topology: a point on it, a normal, a length, an area, a curvature, an intersection, a new curve or surface, or a solve against them. It is computed in the kernel, never in ops. A feature's own maths on plain values (numbers, 2D loops, frames the feature owns) is neither: it is the feature crate's ("Kernel operations, not features").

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
- **Feature crate:** it is one application feature's maths on values the feature owns; it hands the kernel bodies, curves or surfaces only to build or cut, and calls the kernel for any operation on them through the application's kernel interface, never through a crate of this tree.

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
cad-values         -> (none: serde only)
cad-mesh           -> cad-values (serde, no geometry crate)
cad-geom           -> cad-values, cad-nurbs (next_up/next_down, re-exported from solidcore-numerics)
solidcore-numerics -> (none)
cad-nurbs          -> solidcore-numerics (next_up/next_down only)
cad-refusals       -> (none; thiserror only)
solidcore-failure  -> (none)
solidcore-record   -> cad-values (no geometry crate)
solidcore          -> the kernel's own crates (re-exports only, no code)
solidcore-offset   -> solidcore-blend, solidcore-sweep, solidcore-kernel
solidcore-blend    -> solidcore-sweep, solidcore-kernel
solidcore-sweep    -> solidcore-kernel
solidcore-kernel   -> solidcore-failure, cad-geom, cad-nurbs, cad-refusals
solidcore-convert  -> solidcore, solidcore-record
solidcore-ops      -> solidcore, solidcore-record, solidcore-convert, cad-geom, cad-nurbs, cad-refusals
solidcore-tess     -> solidcore, solidcore-record, solidcore-convert, cad-mesh
apps               -> solidcore-ops, solidcore-record, solidcore-tess
feature crates     -> cad-values only; a kernel through the application's kernel interface
```

- **`solidcore` is the kernel's one public crate.** It holds no code: it re-exports the kernel's own crates, so every `solidcore::<module>::…` path names the same item wherever the module lives. Nothing but `solidcore` and the kernel's own crates names a crate behind it.
- **Inside the kernel, a crate depends only on crates below it.** Its code is being cut into layered crates, from the top down: `solidcore-sweep`, `solidcore-blend` and `solidcore-offset` are cut, and `solidcore-kernel` holds what is not cut yet. `layers.toml` gives every crate its layer and assigns each module still in `solidcore-kernel` to the crate it will be cut into (numerics, base, geom, nurbs, geometry, intersect, brep, from the bottom). A reference from one of those modules up to a module of a higher layer is listed in `scripts/ci/layer-violations.tsv`; the list only shrinks, and a crate is cut once no row points into it.
- **A feature crate** (SolidCraft's `crates/feature-*`) holds one feature's maths and names no crate of this tree but `cad-values`. When a feature needs an operation any CAD app would need and the interface lacks it, the operation is added as a pair: an entry in the kernel interface and its implementation in `solidcore-ops` over the kernel's own. Laying a developable surface flat with proved bounds is such an operation (`solidcore::develop`); what a sheet metal part is made of is the feature's.

- **`cad-values` belongs to no kernel.** It lives in this tree so the mirror builds on its own, but it depends on nothing here, and an application may name it without naming solidcore: an app that reaches its kernel through an interface takes its points, planes and profiles from it.
- **`cad-mesh` belongs to no kernel either.** It depends only on `cad-values` (and serde), and tess re-exports its `Mesh`, so the mesh tess builds and the mesh an app draws are one type: an app that reaches its kernel through an interface takes the mesh shape from it, with no copy. The same holds for the display plan: an app reads tess's `TessPlan` through `cad_mesh::DisplayPlan`, its surfaces borrowed, with no copy.
- **`cad-geom` belongs to no kernel, and computes.** It holds the placement maths an application needs even with no kernel behind its interface (a stub build still places and measures things), on plain arrays and on `cad-values`' points and planes; its one other dependency is `cad-nurbs`, for the single copy of `next_up`/`next_down` its certified interval rounds outward with. Each function keeps the arithmetic of the kernel code it came from, so results are bit-identical; the kernel's `Transform` and `Vec3` call it for the same operations, so there is one implementation, and a test in `solidcore-kernel` pins the two together. It is a shared-maths exception to the rule above that kernel and application maths are two libraries.
- **`solidcore-numerics` is the bottom of the kernel's crates.** It holds plain-number maths with no dependency at all, today the one-ulp steps (`next_up`, `next_down`) every certified bound rounds outward with. It is the first crate cut from the kernel's planned layers (`layers.toml` `[planned]`); the modules `layers.toml` assigns to it move into it as their references to higher layers go. The facade re-exports it as `solidcore::numerics`, and an application may depend on it directly.
- **`cad-nurbs` belongs to no kernel, and computes.** It holds spline maths on plain numbers (the B-spline basis and its span search, a local basis's knot splits and Bernstein coefficients, the rational rim gap bound); its one dependency is `solidcore-numerics`, for the one-ulp steps it rounds that bound outward with. The kernel's plan evaluator calls it and re-exports it, so the kernel and an application that evaluates its own splines run one implementation. It is the only neutral crate without the no-geometry ban: shared maths is its job.
- **`cad-refusals` belongs to no kernel either.** It holds the typed refusals an application reads by their variants (a datum construction's, a dome's) with their words, and depends on nothing in this tree; ops and the kernel re-export them, and map the kernel's own failures onto them, so a refusal is defined once and an application's kernel interface names it without naming solidcore.
- **Apps never depend on `solidcore` directly.** A modelling call goes through `solidcore-ops`. A number an app needs (a distance, an area, a nearest face) is an ops call.
- **The kernel depends on no other layer.** Record ↔ kernel conversion is `solidcore-convert`'s job, so the kernel never sees the record.
- **Tess calls the kernel's evaluator.** Its own fast evaluator is allowed only if it is private, display-only, and never reachable from ops or the apps. A display mesh never decides anything a model depends on.

## 4. What each rule is enforced by

| Rule | Check |
|---|---|
| The dependency edges in §3; consumers name only `solidcore`, never a crate behind it | `cargo xtask layers`, from `cargo metadata` and `layers.toml` |
| No new upward reference between the kernel's modules that are not cut into crates yet | `cargo xtask layers`: `scripts/ci/layer-violations.tsv` only shrinks |
| `solidcore` holds only re-exports | `cargo xtask layers` |
| The neutral values, mesh and refusals, the record, the conversion and ops compute no geometric quantity | clippy `disallowed-methods` in `cad-values`, `cad-mesh`, `cad-refusals`, `solidcore-record`, `solidcore-convert` and `solidcore-ops`: `f64::{sqrt, cbrt, hypot, sin, cos, tan, asin, acos, atan, atan2, powi, powf, exp, ln, mul_add}`, and the kernel's vector and matrix methods (`dot`, `cross`, `normalize`, `length`, `transform`, …). None of them depends on a maths crate. Comparing a returned number with a tolerance, and scaling it for display, stay allowed |
| Apps compute nothing on a body's curves or surfaces | `cargo xtask app-geometry` in each app: a shrink-only allowlist of the remaining sites (as SolidCraft's `xtask/mesh-decisions.txt`). The list never grows; each refactor PR deletes its lines |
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
