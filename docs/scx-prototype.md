# scx prototype: SolidCraft on the scx kernel

Branch `scx-prototype` (brett19/solidcraft), started 2026-12-04 from tangency-labs/solidcraft
`3c0f5c97f2` against brett19/scx `9f0b69e29`, moved to scx `133bdf155` on 2026-12-05. scx
itself is unchanged. What it lacks is listed
under [Missing from scx](#missing-from-scx); SolidCraft's own share of the work is under
[Work on SolidCraft's side](#work-on-solidcrafts-side).

## How it is wired

The plan for landing it in SolidCraft is in [scx-landing-plan.md](scx-landing-plan.md).

scx is an adapter behind SolidCraft's kernel interface, as `docs/design/kernel-layer.md` lays out.
It is not a switch inside solidcore's wrapper. The pieces:

- **`crates/kernel-scx`** (`solidcraft-kernel-scx`): `ScxKernel` implements `HeldKernel` and
  `ScxBody` implements `HeldBody`. A body scx makes stays an `scx_brep::Brep`, and the router asks
  scx for each operation it routes.
- **The composition root** (`apps/solidcraft-cli/src/lib.rs`, `install_kernel`) registers scx
  when `SOLIDCRAFT_KERNEL` is unset. `SOLIDCRAFT_KERNEL=solidcore` runs solidcore alone, for
  comparison.
- **Adoption** (new in `kernel-api`: `HeldKernel::adopts` / `adopt`). The router hands scx every
  operand it does not hold, from the operand's record. A boolean between a solidcore body and an
  scx body therefore runs on scx, not solidcore. Each adoption is counted
  (`held_kernel::adoptions`).
- **No fallback: unported.** scx replaces solidcore, so nothing falls back. An operation scx
  does not take, refuses or fails is the step's error. So is a solidcore computation on a body
  scx holds: an SMLib operation on its record (`Body::require_brep`, failed by the outermost
  `guard`). Reading the record as data (naming, history) is allowed and counted as a record read.
  The CLI prints the unported steps by kind at the end of a run (`held_kernel::unported_counts`).
- **Where the adapter stops** is one call, `gaps::unported(Gap::…, why)` in `crates/kernel-scx`.
  It gives `BackendError::Unported { gap, why }`, shown as `unported (<owner> gap <n> <Name>):
  <why>`. `Gap` has one variant per row of `docs/scx-gaps.md` with its owner: `scx` (scx lacks
  it), `wire` (scx has it, the adapter does not call it yet) or `adapter` (SolidCraft's work).
  `grep -rn 'Gap::Name' crates/kernel-scx` lists the places to port when a gap closes. Delete
  the variant once they are gone, and the compiler confirms none is left.

### How bodies cross

- **Into scx (adopt):** the record is saved as `SCBREP05` and opened by `solidcraft_solidcore_compat`
  (`Trust::Heal`). The id each record entity was built with is kept, so history on an adopted
  operand names the operand's record indices.
- **Out of scx:** the scx body is written as an `ExactBody` (`crates/kernel-scx/src/exact.rs`,
  following scx's own STEP writer's orientation rules) and assembled into the record by the
  router's assembler (`solidcraft_kernel::exact::assemble`). Nothing goes through a file.
- **History:** scx's `Changes` are mapped onto SolidCraft's history
  (`crates/kernel-scx/src/history.rs`).
  - Kept, split, merged and coincident entities become face and edge origins.
  - An edge with no edge origin is named by where its two faces meet.
  - The router renumbers and checks the result as for any held kernel.

The record is made when the body is made, not lazily. That way the body's topology and history
can be given in record indices.

### What scx takes so far

| Family | On scx | Falls back to solidcore |
|---|---|---|
| Primitives | box, cylinder, sphere, torus (cylinder seam at solidcore's angle) | |
| Booleans | union, cut, intersect | NURBS meetings; operands scx cannot adopt |
| Profiles (`ops/profile.rs`) | extrude, revolve, tapered extrude of lines and arcs | free-form runs, high-degree Béziers, parabola/hyperbola, `extrude_material`, taper with a foot or a section off the start |
| Blends (`ops/blend.rs`) | fillet, fillet_each, fillet_removing, chamfer, two-sided chamfer, carried-face variants (plain case) | set-back corners (scx's corner differs), lean ties, carried faces, overflow cases scx refuses |
| Sweeps (`ops/sweep.rs`) | plain sweeps along lines and arcs, lofts without rails or holes | anything whose walls scx holds as procedural surfaces (helices, twist, scale), rails, free-form paths, pyramids, domes |
| Offsets (`ops/offset.rs`) | shell, thicken, offset faces, transform face, draft | see `docs/scx-gaps.md` §5 |
| Splits (`ops/split.rs`) | split faces by a plane, face, line or circle; split body by a plane | curved tools, sheets, trims |
| Queries (`queries.rs`) | bounds, mesh, ray, classify, mass, check, store/restore, face and edge geometry, move | bodies with procedural faces (bounds), faces the record split at a seam |

Every scx call runs on a work budget (`WORK_BUDGET`): scx's own default is unlimited.

## Results

### Adapter tests

`cargo test -p solidcraft-kernel-scx -- --test-threads=1` (the fallback counters are
process-global, so the tests run one at a time): 59 tests across `scx_kernel`, `profile`,
`blend`, `sweep`, `offset`, `split`, `queries` and `crossing`, each against solidcore and closed
forms. All pass.

### The kernel rig on scx `133bdf155` (2026-12-05)

1,044 cases, once on solidcore and once on scx, one process per case:

| | Cases | On `9f0b69e29` |
|---|---|---|
| Pass on both | 991 | 982 |
| Pass on scx only | 4 (three sloped-basin fillets, a Y-junction round) | 4 |
| Fail on both, or crash on both | 25 | 25 |
| Pass on solidcore, not on scx | 24 | 33 |

The new scx reads solidcore's thread `Sweep` surfaces, but builds them on their NURBS net. 12
thread and coil cases then ran past the rig's 5-minute limit. Measured later, the boolean itself
was fast and the time went to scx's full check of the result (`docs/scx-thread-timing.md`). The adapter therefore
leaves any body with a `Sweep` face on solidcore (`adopt`, gap 1). Before the ports (primitives
and booleans only), scx fell back 1,009 times on extrude, 249 on fillet, 94 on chamfer, 72 on
sweep and 64 on revolve. Now:

| Calls | Cases | What |
|---|---|---|
| 81 | 48 | boolean: scx failed (most are threaded bodies kept on solidcore) |
| 54 | 49 | sweep: scx failed (procedural walls, refused on purpose) |
| 40 | 20 | extrude: scx failed (tapered conics, free-form runs, conics) |
| 34 | 34 | fillet: scx failed |
| 6, 5, 4, 4, 3, 2 | | shell, split, revolve, chamfer, thicken, offset_faces |

The new scx fixed nine of the old regressions. They were the `1207` fillets with a boss arc, the
peg and concave-arc `report-*` rounds at r2, the `1140` hollow lofted tubes, `sweeps/2005` and an
L-bracket refusal. One fillet case is new: `1207-…-after-boss-arc-round`. These 24 remain (bugs,
to report once scx claims parity):

| Cases | What |
|---|---|
| 12 | Fillets whose result is not SMLib's: a torus where SMLib makes a rolling-ball blend (`cov-fillet-exact-*`), G0 at blend seams (`1207`, `4174`), a pocket rim, `1390` refused for another reason |
| 4 | `report-*` concave-and-front rounds at r5/r7 and the step peg |
| 2 | `cov-split-face-*`: one face fewer than solidcore |
| 2 | `cov-patch-*-torus`: torus parameterised differently (adapter) |
| 1 each | isocurve frame (adapter), `shell/12` split-face piece, `shell/566`, `shell/4567` spline vase, `booleans/3612`, `crashes/4092` |

## Missing from scx

The list of API and feature gaps for the scx team is [`docs/scx-gaps.md`](scx-gaps.md) (47
items rechecked against `133bdf155`: 10 closed, 18 partial, 19 open; no bugs: those wait until scx believes it has parity). Per-family evidence was gathered by
one agent per family; their reports are summarised there.

## Work on SolidCraft's side

- **The assembler** (`solidcore-step::assembly`, via `solidcraft_kernel::exact::assemble`):
  - It is 30–58 ms of every scx result, against scx's sub-millisecond boolean. Passing scx's own
    pcurves (`ExactUse::pcurve`) would spare the fitting.
  - It turns a cylinder face that wraps its axis around a partial band into a spline (the peg
    family above).
  - It cannot make a pcurve of a B-spline edge on a spline face.
- **A lazy record.** The adapter makes the record eagerly, so that topology and history are in
  record indices. Giving topology and history in scx's own ids instead (the router renumbers them)
  would leave the record unmade until something reads it.
- **Held-body queries.** Giving them from scx (`tessellate`, `bounds`, `mass`, `ray`, `classify`,
  `store`/`restore` via `scx-record`) would cut the 15,000-odd record reads listed above.
- **Router change:** `Body::mesh_plan` refused to plan the record of a held body even when the
  kernel gives no triangles. It now plans the record, as the held-body contract says.
- **Primitive conventions:** match solidcore's seam and parameterisation for the torus, sphere and
  box faces (see the regressions).
- **The record has no hyperbola** (5 booleans): scx's results can hold one.
- **Layering:**
  - `crates/kernel-scx` uses `solidcraft-kernel` for `exact::assemble` and
    `topology::of_record`. Both belong in a crate an adapter may use; `cargo xtask layers` will
    object.
  - `named_primitive` and the primitive naming in `smlib_sweeps` were gated to the OCCT build;
    they now serve any registered kernel.
- **Dependencies:** scx is a path dependency on a sibling checkout (`../scx`). A git dependency
  pinned to a commit would let others build the branch.
