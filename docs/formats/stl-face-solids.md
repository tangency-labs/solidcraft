# Face-grouped and unit-scaled STL and OBJ mesh exports

CFD and CAE meshers such as OpenFOAM's `snappyHexMesh` and `cfMesh` assign boundary patches from
named surface regions: `solid <name>` ... `endsolid <name>` blocks in ASCII STL, or `g <name>`
face groups in Wavefront OBJ. SolidCraft writes both from the same welded export mesh as its plain
STL and OBJ exports (`file.export`, `file.export_stl`, `file.export_obj` and `file.save_mesh`).
The default, `solids: "body"` with `units: "mm"`, leaves every existing export unchanged, byte for
byte.

## Per-face blocks (`solids: "face"`)

Pass `solids: "face"` on ASCII STL (`file.export` with `format: "stla"`, `file.export_stl` with
`ascii: true`, or `file.save_mesh` on STL) or on Wavefront OBJ (`file.export` / `file.export_obj` /
`file.save_mesh` on OBJ):

```text
solid F1:+x
  facet normal ...
  ...
endsolid F1:+x
solid F1:-x
  ...
```

```text
# SolidCraft OBJ export (mm)
v ...
g F1:+x
f 1 2 3
...
```

- **One block per B-rep face** that has triangles, welded across the whole body first so adjacent
  groups meet at identical vertices (and share 1-based `v` indices in OBJ, with no seam cracks).
- **Block name:** the face's persistent name (`model.faces`, or a custom override in `face_names` /
  `named_selections`). Any character outside printable ASCII becomes `_`, led by `<Body>_` when
  several bodies are exported, and deduplicated with `_2`, `_3`, ... when needed.
- **No material sidecar on grouped OBJ:** grouped OBJ exports write a single `.obj` file without
  `mtllib` or `usemtl` lines so OpenFOAM's `OBJsurfaceFormat` never conflates materials with
  boundary regions.

## Named boundary groups (`solids: "named"`)

Pass `solids: "named"` (or omit `solids` when passing `named_selections` or `face_names`) together
with `named_selections` (`true` for every face-only named selection touching the exported bodies,
or an ordered list `["inlet", "outlet"]`) and/or explicit `face_names`
(`{"Channel": {"F1:+x": "inlet"}}`), matching `docs/formats/step-face-names.md`:

- **Merged patches:** all faces sharing a label merge into a single `g <name>` (OBJ) or
  `solid <name>` (ASCII STL) block.
- **Unnamed faces:** by default (`unnamed_solid` omitted), faces on `<Body>` without an assigned
  label group under `<Body>`. Passing `unnamed_solid: "walls"` merges all unnamed faces across
  exported bodies into one `walls` group; passing `require_named_faces: true` refuses the export if
  any exported face has no assigned name.
- **Strict region tokens:** labels sanitize to `[A-Za-z_][A-Za-z0-9_.-]*`. Two distinct labels that
  map to the same token, two different names on one face, or a named group with zero triangles fail
  fast before any file is written.
- **Area telemetry:** replies include `solid_groups: [{name, label, unnamed?, faces, triangles, mesh_area, exact_area?}]`
  in squared output units, so callers can compare tessellated patch areas against exact B-rep
  surface areas directly.

## Output length units (`units`) and OBJ provenance stamps (`stamp`)

- **Length units (`units`):** `STL` (binary and ASCII) and `OBJ` accept `units` (`"mm"`, `"cm"`,
  `"m"`, `"in"` or `"ft"`, matching `file.insert_mesh`). Coordinates are divided by `mm_per_unit`
  after tessellation and normal evaluation (`chord` remains in millimetres). When `units` is
  explicitly supplied, the reply includes `units`. Self-describing formats (`STEP`, `3MF`, `GLB`,
  `OpenUSD`) refuse `units`.
- **OBJ provenance stamp (`stamp: true`):** `file.export` and `file.export_obj` on `.obj` embed
  leading `# solidcraft:<key>=<value>` comments and return `stamp` in the reply;
  `file.verify_export` reads `.obj` stamps back alongside `.pdf`, `.svg` and `.step` exports. STL
  has no comment or metadata header syntax and refuses `stamp: true`.

## Exact B-rep feature edges on OBJ (`feature_edges: true`)

Pass `feature_edges: true` on `OBJ` (`file.export`, `file.export_obj` or `file.save_mesh`, default
`false`) to append Wavefront OBJ `l <v1> <v2>` line segments referencing the shared 1-based `v`
vertex table:

- **Exact B-rep creases and patch boundaries:** every non-seam sharp B-rep crease (including
  shallow creases below heuristic dihedral-angle thresholds), every open sheet boundary, and —
  when `solids` is `"face"` or `"named"` — every edge separating two distinct exported face groups
  is emitted. Periodic surface seams internal to a single group and `G1`-smooth internal tangent
  joins are excluded.
- **Single-file `snappyHexMesh` workflow:** OpenFOAM reads the same `.obj` file as both
  `triSurfaceMesh` (triangles and `g` patch regions, ignoring `l`) and `featureEdgeMesh`
  (`features ( { file "part.obj"; level 2; } );`, reading `v` and `l` and ignoring `f`/`g`),
  avoiding heuristic `surfaceFeatureExtract` passes and separate `.eMesh` files. The reply reports
  `feature_edges` (the count of `l` segments written).

## Watertightness check (`require_watertight`)

- **Strict guard (`require_watertight: true`):** Supported on `STL` (binary and ASCII), `OBJ`, and
  `3MF` (`3mf` and `3mf-tagged`) across `file.export`, `file.export_stl`, `file.export_obj`,
  `file.export_3mf`, and `file.save_mesh`. Refuses the export before writing any file if any
  exported body has open, non-manifold, or inverted-winding edges at the file's precision (including
  open surface bodies), and returns per-body counts in `mesh_topology` (`body`, `watertight`,
  `open_edges`, `non_manifold_edges`, `inverted_edges`) on success.
- **Report only (`require_watertight: false`):** Writes the file as usual and includes
  `mesh_topology` in the reply so callers can inspect edge-defect counts without failing. Omitting
  `require_watertight` leaves existing replies and defaults unchanged.
