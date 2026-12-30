# Mesh decisions

Functions that decide geometry with a mesh today, one file each:
`<source path>/<function>.txt` holds what the function decides with the mesh, on one line. A method
`Type::name` is the file `Type.name.txt`, so `crates/doc/src/eval.rs:blend_edges_on` is
`crates/doc/src/eval.rs/blend_edges_on.txt`.

`cargo xtask mesh-decisions` (xtask/src/mesh_decisions.rs) fails on a function that uses a mesh
outside display, export, previews and mesh bodies and has no file here, and on a file whose
function no longer does: a fix deletes its file in the same pull request. Never add a file: decide
with exact geometry (`Body::exact_bounds`, `kernel::apart`, the B-rep's faces and edges). These are
truck-era uses SMLib answers exactly. One file per function means two fixes never touch the same
file, so they never conflict.

The files marked "drawings branch only" are on the `drawings` branch alone and must be cleared
before it lands on main.

## Fix first: decisions that change with the tessellation

Most sites here give the same answer whichever mesh they read. The ones below do not: switching
the hidden reference mesh (`ModelBody::mesh`) to another tessellation mode at the same chord,
and nothing else, changes these tests' results (tangency-labs/collaborators#14). Each passes
today only because its expected value came from one particular mesh, so a new chord, a kernel
update or another kernel can silently change these designs. Fix these first: take the answer from
the exact faces and edges, and make the test assert the exact value with its derivation, not the
value a mesh gave.

| Test | What changed with the other tessellation |
|---|---|
| `a_filleted_corner_virtual_sharp_recovers_original_size_updates_and_repairs` | the dimension repair finds "no edge at [20, 40, 30]" |

A fix that makes one of these exact removes its row here, along with the site's file above.
