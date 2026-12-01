# Parasolid source B-rep → SolidCraft native B-rep / ImportRecords

**Status:** design and gating plan only. There is not yet a converter in this document's scope. The current `crates/io/src/parasolid.rs` only returns a Parasolid-native source model.

## 1. Two models are not interchangeable

The parser's `parasolid_core::brep::BrepModel` preserves source document IDs and separates:
- topology: bodies, regions, shells, faces, loops, half-edges, edges, vertices;
- geometry: points, curves and surfaces;
- assembly: assembly definitions, instances and transforms;
- diagnostics and source-node provenance.

SolidCraft's `solidcore_record::brep::Brep` is a compact canonical model in **millimetres**, radians and right-handed Z-up coordinates. It stores indexed regions, shells, faces, edges and vertices; loops are nested in faces; every oriented use of an edge carries a 2D p-curve. A face's parameter domain and each p-curve must agree. The kernel later checks geometry against topology.

Therefore, copying counts or IDs from one model to the other is invalid. Build explicit source-ID → output-index maps, validate references, and preserve first-appearance/canonical order.

## 2. Planned mapping

| Parasolid source | SolidCraft native record | Gate |
|---|---|---|
| `Body` | `RecordBody` | Every body has a valid closed/sheet/wire classification |
| `Body.regions` / `Region` | `Brep.regions` | Region 0 is infinite; material/void and shell incidence must be resolved |
| Parasolid `Shell` back/front faces and wire edges | `Brep.shells` with oriented faces/wires | Face orientation must be consistent with natural surface normals |
| `Face` and its loop chain | `Brep.faces` and nested `Loop` | Outer loop first; inner loops ordered and oriented correctly |
| `HalfEdge` around a loop | `OrientedEdge` inside the loop | Preserve traversal direction, seam uses and per-use p-curves |
| Parasolid `Edge` plus all half-edge rings | `Brep.edges` and `Edge.uses` | Edge radial-use order, interval, start/end vertices and tolerance must agree |
| `Vertex` and point geometry | `Brep.vertices` | Source unit conversion and tolerance conversion are mandatory |
| `CurveGeometry` | `Brep::Curve` / optional NURBS curve | Exact parameter interval and orientation; no unmarked approximation |
| `SurfaceGeometry` | `Brep::Surface` / optional NURBS surface | Exact parameter frame, normal sense and face domain |
| `SurfaceParametric` curve on a surface | `Curve2` p-curve | Resolve the 2D parameter curve and retain its interval on the 3D edge |
| `Assembly` / `Instance` / `Transform` | `RecordBody.copy_of`, `placement`, `path`, `StepNode` tree | Preserve nested transforms, negative instances, repeated-part identity and names |

## 3. Geometry support policy

The first importer must prefer exact mappings and fail closed:
- Direct mappings to plane, cylinder, cone, sphere, torus, line, circle and ellipse may be allowed when frames, orientation, domains and edge intervals are fully determined.
- NURBS curves/surfaces require exact degree, knots, multiplicities, control vertices, rational weights, periodicity and closure. Do not approximate control points to fit a different degree or knot vector.
- A `SurfaceParametric` edge use needs its own p-curve, even when two uses of a seam edge share the same 3D edge.
- Parabola/hyperbola, intersection curves, blended edges, offset/swept/spun surfaces, blend definitions, mesh surfaces and unsupported source nodes need an explicit exact mapping or a diagnostic that prevents a "complete" import. Never silently replace them with a polyline or mesh.
- Dummy fins, ring edges, degenerate/pole loops, vertex shells and wire shells need dedicated tests; they cannot be dropped as cleanup.

## 4. Units and placements

The parser's source coordinates remain in source units. A correct import must:
1. determine the transmit file's length unit from a verified source/header/catalog field (or require a user choice);
2. convert all point coordinates, radii, tolerances, linear resolutions, NURBS control coordinates and transform translations to mm exactly once;
3. leave angles and curve parameters in their native units (normally radians/parametric values), unless a mapping explicitly requires conversion;
4. convert instance transforms to SolidCraft's column-major 4×4 millimetre placement convention, preserving rotation, scale and nested assembly composition;
5. validate that transforms are finite, non-singular where required and do not introduce unsupported perspective.

Do not infer mm merely because SolidWorks is the writer or because a cylinder diameter "looks right".

## 5. ImportRecords construction

For each unique source body:
- build one canonical `Brep`;
- run `Brep::validate()` and kernel admission/geometry checks before creating an import record;
- retain source-face provenance in `RecordBody.face_origin`;
- record product path, body name, visibility and appearance where the parser has verified source metadata.

For repeated component instances:
- keep one source body record and create later `RecordBody` entries with `copy_of` to preserve repeated-part identity;
- keep placement on each instance and construct the `StepNode` tree from the source assembly graph;
- do not flatten assembly geometry into world coordinates unless explicitly creating a flattened-import mode.

The finished `ImportRecords` must pass `records_import_shared` (or the appropriate native records admission path) and reopen through the existing import feature system. The source file must not be required after the `.sc` document is saved.

## 6. Required test fixtures and acceptance gates

1. **Single analytic part:** block with a cylindrical through-hole. Check the exact cylinder diameter, bounding box, volume, topology, face count and edge count against the source CAD.
2. **Repeated part:** two or more instances of the same part with translations and rotations. Check one shared part definition, distinct placements, correct tree paths and correct world positions.
3. **Nested assembly:** subassembly inside a parent assembly, with both parent and child transforms.
4. **NURBS:** one rational NURBS surface and one rational NURBS trim/edge.
5. **Special topology:** seam edge with two p-curves, inner loop/hole, degenerate vertex loop, wire shell and sheet body.
6. **Unsupported entity:** prove the importer refuses or records a blocking diagnostic rather than silently degrading the geometry.
7. **Persistence:** File → Open X_T → Measure → Save `.sc` → close → reopen `.sc` → Measure again.
8. **Performance:** benchmark actual 224 MB source on a recorded Windows x64 machine; report elapsed time, peak memory, body/face/edge counts and diagnostics.

Release gates:
- no topology-invalid records;
- no unaccounted source mapping losses;
- exact measured cylinder diameter and stable volume/face/edge counts;
- repeated instances and placements preserved;
- save/reopen round-trip passes;
- Windows x64 Release build passes.

## 7. Current blocker and safe next action

The current parser preflight is intentionally read-only. First run `scripts/parasolid-preflight.ps1` on the real `TOOLS TEST-1.x_t` file and save the printed schema basis, completeness, topology validity, body/face/edge/vertex counts and every diagnostic. That output tells us which exact curve/surface/topology adapters are needed.

Until that evidence is available, do not expose `.x_t` / `.x_b` in the File → Open filter and do not create an `ImportRecords` object from the source model.
