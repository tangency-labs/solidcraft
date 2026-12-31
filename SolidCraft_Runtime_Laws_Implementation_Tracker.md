# Runtime laws implementation tracker

[Goal](SolidCraft_Runtime_Laws_Goal.md) · [Plan](SolidCraft_Runtime_Laws_Plan.md) · [Learnings](SolidCraft_Runtime_Laws_Learnings.md)

Development base `245a2c62508`, clean working tree and index. Keep status,
evidence and next action here. Keep design decisions in the plan and
reusable findings in Learnings. Update these records with each increment.

| Step | Status | Evidence or next acceptance check |
|---|---|---|
| R0 | Passed on `4361033466a` | Nine volume references, 10 compiled-law unit tests and five release integration tests. Worst position bound 0.002865 mm on S4. |
| R1 | Passed | `runtime-r1.log` records 15 passing law tests including 5 new parser, edit, numeric and limit tests. Changing A from 3 to 1 gives 13 then 11 mm at the origin. The malformed cosine reports component 1, byte 17. |
| R2 / R2a | Implemented and tested | `runtime-bounds.log` records 19 passes. Tests cover both mixed derivatives and domain checks across parameter edits. `runtime-face.log` includes fourth-order interval coefficients. |
| C1 / C2 | Core tests passed | `runtime-all-final.log` includes analytic line, circle, helix, spiral, stationary point, nose curvature, gap, area and chord scaling checks. |
| C3 | Prototype passed | Sampled two branches, created a sketch and extruded it. Still need a certified sketch fit and editing of the original laws. |
| C4–C5 | Planned | Camber, loft and sweep. |
| P1 | Core tests passed | Checked the lid, zero Jacobian, orientation reversal and a nonperiodic endpoint at 2π. A bound for the lid before stitching was 3.574 × 10⁻¹² mm, rounded up. Integrated volume 13,600 mm³. |
| P2 / P3 | Prototype passed | The sheet and stitched box were saved, reopened and measured. The box survived a Python edit, undo and redo. Its five flat faces are planar polynomial nets. Native plane neighbours, sheet trimming, sections, Boolean tests and general validity checks remain open. |
| R3 | Optional | Symbolic comparison and bounded derivative display. |
| R4–R5 | Planned | Fitted runtime torus, verification and exchange. |
| R6 / P4 | Planned | Shared command, document, Python and UI workflows. |
| R7 | Planned | Runtime spherical laws. |

**Next increment** — Implement one persisted bounded graph feature through
the shared command and document paths. Use the lid as the acceptance case.
Preserve its face and edge identities, expose the same inputs in the
existing UI and generated Python interface, and test invalid edits.
The current script keeps the equations beside the designs. Opening a
design by itself exposes the fitted geometry and normal timeline features.

## Checkpoints

- R1 used 413 formatted production lines including documentation. The
  parser and evaluator with Jet support stay under the 500-line review
  threshold. Interval functions, validation and geometry have their own
  modules. No new Rust dependency.
- The final library run passed 1,340 tests with only the existing
  `simplify_timing` benchmark ignored. The release law integration suite
  passed seven tests including all nine compiled fixtures and the new
  patch tests. Clippy passed with warnings denied for the library,
  tests and runtime example. The wasm32 library check passed.
- These checks cover cad-geom and the example workflows. The local
  SolidCore CLI and generated client are from the earlier compiled-law
  work. The evaluator runs separately. No rebuild of the desktop app,
  whole-workspace CI or interactive UI verification in this increment.

## Reproduce the Python demonstration

From the repository root, use the pinned toolchain. The local paths below
refer to the existing [SolidCore CLI and Python client](examples/compiled-laws/README.md#build-the-application-and-python-client).
Use a new results directory on each run. The evaluator takes one JSON
definition on standard input and returns a control net or sampled curve.

```powershell
$work = (Resolve-Path ../law-d983-run).Path
$env:RUSTUP_HOME = "$work/rustup"
$env:CARGO_TARGET_DIR = "$work/latitude"
$env:CARGO_BUILD_JOBS = '1'
$env:CARGO_INCREMENTAL = '0'
$env:PYTHONPATH = "$work/client"
$cli = "$work/appcheck/debug/solidcraft-cli.exe"
$eval = "$work/latitude/release/examples/runtime_law.exe"
cargo +1.100.1 build --manifest-path solidcore/Cargo.toml --locked --release -p cad-geom --example runtime_law
py -B examples/compiled-laws/runtime_demo.py "$work/runtime-next" --evaluator $eval --cli $cli --audit
```

With `--case lid --bulge 2` the script builds just the sheet and box
with a 2 mm central bulge. The supported amplitude is 0 through 5 mm.
The [Python script](examples/compiled-laws/runtime_demo.py) generates
the JSON examples used by the [Rust evaluator](solidcore/crates/cad-geom/examples/runtime_law.rs).
The prototype JSON uses arrays for intervals and a list of named bindings.
The command schema in the plan is still a proposal.

| Model | Measured evidence |
|---|---|
| Lid.sc | Open sheet, one face, four edges, four vertices, area 1,226.2481 mm². |
| LawBox.sc | One closed shell, six faces, twelve edges, eight vertices. 13,600 mm³ at 3 mm bulge, 12,533.3333 mm³ at 1 mm. Undo and redo restore both volumes. |
| NACA0012.sc | One closed shell, four faces. 8,220.9962 mm³ for a 100 mm chord and 10 mm extrusion against 8,221 mm³ analytically. |

Separate IGES and STEP imports of both solids matched their CAD volume
and kernel counts. The actual binary STL meshes passed connectivity,
orientation, edge pairing, vertex link and signed volume checks. Volume
errors were 0.036% for the box and 0.150% for the aerofoil, rounded up.
No slicer or physical print was tested.

Run logs are in the sibling `../law-d983-run/` folder. Use the pinned
toolchain, one build job and an external Cargo target directory.
