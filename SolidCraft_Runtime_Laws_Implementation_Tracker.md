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
| R2b | Square root passed geometry, curve, CLI and headless UI checks | Shared function table, real value at zero, strictly positive arguments for derivatives and smooth surfaces. See the square root checks below. |
| C1 / C2 | Core tests passed | `runtime-all-final.log` includes analytic line, circle, helix, spiral, stationary point, nose curvature, gap, area and chord scaling checks. |
| C3 | Desktop and Python passed | Equation Curve accepts curve.v1. Both NACA 0012 variants extrude and rebuild after chord and thickness edits. The circle exercises rename, undo, redo and rollback. |
| C4 | NACA 2412 example passed | Four explicit branches meet at the published normal-offset stations. Editable camber location and automatic branch changes remain outside this example. |
| C5 | Passed | Tapered wing loft and helical sweep reopened and passed STEP, IGES and STL checks. |
| P1 | Core tests passed | Checked the lid, zero Jacobian, orientation reversal and a nonperiodic endpoint at 2π. A bound for the lid before stitching was 3.574 × 10⁻¹² mm, rounded up. Integrated volume 13,600 mm³. |
| P2 / P3 | Sheet, stitching, pocket and trimmed tops passed | Tested flat net neighbours by sewing and native planes and cylinder by splitting stock. Independent sheet trimming, sections, gap rejection and general validity checks remain open. |
| R3 | Optional | Symbolic comparison and bounded derivative display. |
| R4–R5 | Planned | Fitted runtime torus, verification and exchange. |
| R6 / P4a | Document and Python passed on changes to `a1a2c48747c` | Versioned polynomial graph in the Surface dialog and generated Python commands. |
| P4b | Desktop, CLI, headless dialog and native Python workflows passed | Independent XYZ expressions persist through edits, undo, redo, fresh reopen and downstream Thicken. The larger Rust test build ran out of disk space. |
| Singular examples | Two solid constructions passed | Hollow Klein bottle and filled Roman surface. Both have sound native bodies, STEP and IGES round trips and manifold STL exports. |
| R7 | Planned | Runtime spherical laws. |

The Rust test executable for the entire command engine failed to
build when LLVM ran out of disk space (`xyz-app-tests.log`). The
filtered engine and UI unit suites remain unconfirmed. A small
standalone test linked the built desktop libraries and ran SolidCraft's
headless UI harness. Creating a default sheet, editing both equation
formats and refusing ln(0) while preserving the feature and body
passed. See `../law-d983-run/law_dialog.rs` and `law_dialog_test.log`.
Full workspace CI remains outstanding.

## Editable law curves

The [Python examples](examples/compiled-laws/runtime_curves.py) use
the native `curve.v1` command and store the source in the sketch. Open
**Sketch → Create → Equation Curve → Form → Law Curve**. Enable
**3D Sketch** to see the optional z field. Right-click a saved curve
while editing its sketch and choose **Edit Equation Curve**. For a dense
spline, zoom in and click between fit points to get the curve menu.

The release `cad-geom` run passed 1,347 library tests and eight law
integration tests with one benchmark ignored (`curve-geom.log`). Strict
Clippy passed (`curve-clippy.log`). Two document tests exercised saved
resolution, closure and both sides of the NACA 2412 join. The wave
in the dialog took 65 points with a position bound below 0.002768 mm
for 0.005 mm requested. The 3D helix used 129 points with a bound
below 0.003390 mm. These bounds refer to the native cubic curves.

The desktop and CLI build passed (`curve-build.log`). A standalone
test runner linked the built libraries and ran the 39 Equation Curve
tests, including 37 existing cases. It installed the command families
and used public session constructors. All passed after fixing the local
coefficient rename collision (`curve_equations.tests.log`). The three
dialog checks passed too (`curve_ui_tests.tests.log`). These focused
runs do not cover the full workspace. Lists, layers, application geometry,
mesh decisions, UI containers and localization passed with existing
warnings. No new crate dependency was required.

In the desktop app at 1280 × 720, changing A from 5 to 8 updated the
preview. At 12 the preview cleared and OK was disabled. Reopening
at 900 × 600 retained 8. Scrolling to the coefficient and changing
it to 4 worked. In a 3D sketch, the z field accepted `18*t` for
`(A*cos(12*t), A*sin(12*t), 18*t)`. See `../law-d983-run/curve-ui/review/`
and `curve-ui/Wave-and-Helix.sc`. The generated Python create and edit
methods kept the wave's curve ID as the fit changed from 65 to 129 points.

The six cases in `../law-d983-run/curves-audit/` used `--audit`.
Each design reopened in a fresh process as one closed shell. Separate
STEP and IGES imports retained the native topology counts and volume
within one part per million. Each STL passed orientation, paired-edge,
vertex-link and connectivity checks. The largest STL volume error
was 0.414% on the coil, rounded up. The native target was 0.1%.

| Case | Design | Expected mm³ | Measured mm³ |
|---|---|---:|---:|
| ring | Ring.sc | 1,570.79633 | 1,570.68870 |
| foil | NACA0012.sc | 8,221.00000 | 8,220.99606 |
| sharp | NACA0012Sharp.sc | 8,170.60000 | 8,170.59579 |
| camber | NACA2412.sc | 8,228.20916 | 8,228.20286 |
| wing | Wing.sc | 161,131.60000 | 161,131.52283 |
| helix | Coil.sc | 201.30122 | 201.24272 |

Five invalid edits left the circular extrusion unchanged. A radius
edit from 10 to 8 mm gave 1,005.24077 mm³, restored by redo after
undo. Changing the standard section to 80 mm chord and 15% thickness
gave 6,576.79685 mm³ against 6,576.8 mm³ expected.

To reuse the Windows build cache for these checks, run from the repository
root with the local toolchain and a fresh output directory.

```powershell
$work = (Resolve-Path ../law-d983-run).Path
$env:RUSTUP_HOME = "$work/rustup"
$env:CARGO_TARGET_DIR = "$work/appcheck"
$env:CARGO_BUILD_JOBS = '5'
$env:PYTHONPATH = (Resolve-Path python/src).Path
$overrides = @()
foreach ($name in 'solidcraft-engine','solidcraft-ui-egui','solidcraft','solidcraft-cli') {
    $overrides += @('--config',"profile.dev.package.$name.incremental=false",
                    '--config',"profile.dev.package.$name.debug=0")
}
cargo +1.100.1 build --locked -p solidcraft-cli -p solidcraft --bin solidcraft-cli --bin solidcraft --no-default-features --features solidcore --config 'profile.dev.package."*".opt-level=0' @overrides
$cli = "$work/appcheck/debug/solidcraft-cli.exe"
cargo +1.100.1 xtask python --cli $cli
python -B examples/compiled-laws/runtime_curves.py "$work/curves-new" --cli $cli --audit
```

## Square root checks

The five function names are reserved, including `sqrt`. Use independent
XYZ equations for square roots in the Law Patch dialog. The polynomial
height mode accepts only polynomials.

The release run in `sqrt-geom.log` passed 1,345 library tests and eight
integration tests. One existing benchmark was ignored. The cases cover
syntax, names, zero and negative inputs, a singular interior point,
invalid coefficient limits, mixed partials, fourth-order coefficients
and a spherical cap. `sqrt-clippy.log` records a clean strict check.
The rebuilt standalone evaluator matched all 121 samples of
`(t, sqrt(t))` on [0, 1] and rejected `sqrt(t-0.2)` over that domain.

The desktop and CLI build completed in `sqrt-desktop.log`. Open
`../law-d983-run/sqrt-cap/Cap.sc` and edit **Cap**. The law is
`(u, v, sqrt(R*R-u*u-v*v))` with both axes in [−3, 3] and R = 6
in [5, 7]. The 8 × 8 fit achieved a position bound below 0.000552 mm
for a 0.005 mm request. Fresh reopen, a radius edit and undo passed.
The CLI preserved the previous definition and area after five failed
edits, including a singularity possible only at a coefficient limit.
See `sqrt-cap.log`. The small desktop harness checked the default sheet,
editing a nested square root, graph mode and invalid-edit rollback
(`sqrt_dialog_test.log`). Lists, layers, model decision, UI container,
application geometry and localization checks passed. Full workspace
CI and the large Rust engine and UI test executables were not run here.

## Authoring a surface from three equations

The [Python command](examples/compiled-laws/runtime_surface.py) accepts
expressions directly. The paths are set in the reproduction instructions
below. Use the CLI and Python client built with XYZ support, and a fresh
directory for each invocation. The native command needs no helper process.

```powershell
py -B examples/compiled-laws/runtime_surface.py "$work/xyz-next" --cli $cli --u 0 1 --v 0 1 --x '40*u+1.5*sin(6*v)' --y '30*v+2*ln(1+u)' --z '10+A*exp(-u)*cos(6*v)*sin(6*u)' --parameter A 3 0 5 --tolerance 0.005
py -B examples/compiled-laws/runtime_surface.py "$work/xyz-replay" --cli $cli --source "$work/xyz-next/Surface.json"
```

The first example returned a 16 × 16 span fit with a position bound
below 0.000672 mm for a 0.005 mm request. The open design has one
face, four edges and four vertices. The first prototype stored source
beside the design. The native command stores it in the design too.

The upright panel below demonstrates a surface outside the XY height
graph class. Its radius varies with v and its edges rise and fall with u.
It reopened with the same topology and a bound below 0.001215 mm.

```powershell
py -B examples/compiled-laws/runtime_surface.py "$work/panel-next" --cli $cli --u -1 1 --v 0 1 --x '(15+cos(6*v))*cos(u)' --y '(15+cos(6*v))*sin(u)' --z '30*v+A*sin(4*u)' --parameter A 3 0 5 --tolerance 0.005
```

Native results live under `../law-d983-run/xyz-saved/` and `wall-native/`.
The earlier net-only prototypes are in `xyz-checked/` and `xyz-wall/`.
Replay from JSON reproduced the source and fit report byte for byte.
The command rejected ln at zero, exponential overflow, an unknown
identifier and an unresolved high-frequency sine before creating any
output files. The CLI needs an existing allowed directory at startup.
The script removes its own empty directory after a refused law.
`xyz-final.log` records 1,342 passing library tests,
one ignored timing benchmark and eight passing integration tests.
`xyz-clippy.log` records the strict library, test and example check.
The first example has an independent error check on every actual span.

**Thicken smoke test.** On the first XYZ sheet, Surface → Create →
Thicken with 0.5 mm and New Body produced one closed six-face solid,
12 edges, eight vertices and 618.335795 mm³. A fresh reopen reproduced
these results. See `xyz-saved/ThickPanel.sc` and `native-thicken.log`.
After reopening the design, changing A from 3 to 1 changed the sheet
area from 1,236.935043 to 1,204.700233 mm² and the solid volume to
602.305347 mm³. The face and four edge names were stable. Setting A to
6 failed without changing the model. Undo, redo and a second fresh
reopen passed for both designs. See `xyz-edit.log`, `SurfaceEdited.sc`
and `ThickPanelEdited.sc`.
The original sheet stays in the model. Offset accuracy and the general
case of intersecting side walls have yet to be checked.

## Two self-intersecting examples

Set the paths as in [Reproduce the Python demonstration](#reproduce-the-python-demonstration).
Each run takes a new directory. The units are mm and radians.

```powershell
cargo +1.100.1 build --manifest-path solidcore/Cargo.toml --locked --release -p cad-geom --example klein_wall --example roman_solid
cargo +1.100.1 test --manifest-path solidcore/Cargo.toml --locked --release -p cad-geom --example klein_wall --example roman_solid
py -B examples/compiled-laws/klein_wall.py "$work/klein-next" --generator "$work/latitude/release/examples/klein_wall.exe" --cli $cli --audit
py -B examples/compiled-laws/roman_solid.py "$work/roman-next" --generator "$work/latitude/release/examples/roman_solid.exe" --cli $cli --audit
```

| Result | Faces / edges / vertices | Shells | Volume in mm³ |
|---|---|---|---|
| [Klein wall](examples/compiled-laws/klein_wall.py) | 32 / 64 / 32 | 2 | 27.835793214 |
| Three quarters of the wall | 26 / 56 / 32 | 1 | 20.876844910 |
| [Filled Roman surface](examples/compiled-laws/roman_solid.py) | 12 / 22 / 12 | 1 | 0.085260838 |

The Klein example uses a 0.16 mm wall measured in radial sections at
r = 3 mm. The Boolean reports an intentional sealed cavity. The cutaway
opens it. The Roman example uses the requested bounds with x ≥ 0,
four retained rational patches, four bridge faces and four planar caps.
The first trim gave four 0.04476 mm short-edge notes. Reducing the
azimuth limit to 0.73 radians gave a sound result at the default threshold.
All 324 tested surface points matched the given law within 10⁻¹² mm.

Final results are under `../law-d983-run/klein-solid/` and `roman-solid/`.
The earlier `klein-01/` run predates the switch to deterministic trig.
The native bodies and fresh STEP and IGES imports all returned a complete
`sound` verdict. Mesh checks passed with relative volume differences
of 0.12% and 0.23% respectively. Both generators passed two tests each
and strict Clippy. See the [construction details](SolidCraft_Runtime_Laws_Learnings.md#singular-surfaces).

The native XYZ build also passed both existing Python audits. See
`xyz-regression.log` for the stitched box, pocket and NACA extrusion and
`native-enclosures.log` for the box, dome and wave. The complete message
catalogs and command labels passed the localization check.

## Second increment

The document stores the equation, both domain intervals, local parameter
values and bounds, and a component frame. The active build uses SolidCore
and a freshly generated 0.79.0 client. The [Python demonstration](examples/compiled-laws/runtime_demo.py)
reads the lid back through `timeline.inspect`. No equation file or helper
executable is needed to edit an existing lid. The five neighbours and
the sampled aerofoil still use the external evaluator during creation.

| Check | Result |
|---|---|
| Lid | Fresh reopen preserved the definition. One face and four unique edge names survived the edit. |
| Stitched box | A = 6 rejected, definition and volume unchanged. A = 3 → 1, undo and redo preserved six faces, twelve edges, eight vertices and one shell. |
| Endpoint audits | A = 0 and A = 5 passed the complete lid audit, including pocket, undo, redo and exchange. Original volumes were 12,000 and 14,666.666667 mm³. |
| Boolean cut through the lid | A centred 10 × 10 mm pocket down to z = 8 left 13,117.129630 mm³ at A = 3 and 12,239.043210 mm³ at A = 1. Eleven faces, 24 edges and 16 vertices in one closed shell throughout. |
| Additional command checks | Ten malformed or unsupported inputs rejected. A tilted 3 × 4 mm graph gave 12 mm² at zero slope and 12√2 mm² at unit slope. An underside pocket removed 200 mm³. See `patch-extra.log`. |
| Build and checks | CLI and Python generation passed. Current `xtask` passed lists, layers, mesh-decisions, ui-containers, app-geometry and i18n against the CLI. Existing unrelated warnings remain. |

### Enclosure showcase

The [Python command](examples/compiled-laws/runtime_enclosure.py) uses
the same Law Patch on a native box or cylinder. All three designs passed
save, fresh reopen, source comparison, A = 3 → 1, undo and redo. IGES
and STEP imports preserved topology and volume. The largest relative
STL volume error was 0.042% rounded up. Each mesh had one connected
closed surface with consistently oriented triangle pairs.

| Case | Faces | At 3 mm | At 1 mm |
|---|---:|---:|---:|
| Box | 6 | 3,000.320000 mm³ | 2,706.773333 mm³ |
| Dome | 3 | 3,612.831552 mm³ | 3,298.672286 mm³ |
| Wave | 3 | 3,377.212103 mm³ | 3,220.132470 mm³ |

Saved examples are in `../law-d983-run/enclosures/` and the audit is
in `../law-d983-run/enclosures.log`. With the client and CLI below,
run the following in a new folder. The default run also builds the ripple.

```powershell
py -B examples/compiled-laws/runtime_enclosure.py "$work/enclosures-next" --cli $cli --case Wave --amplitude 3 --audit
py -B examples/compiled-laws/runtime_enclosure.py "$work/ripple-next" --cli $cli --case Ripple --amplitude 1.2 --audit
```

### Pond ripple

Use `../law-d983-run/ripple-02/Ripple.sc` with the updated SolidCraft
build. Edit **Roof** in the timeline. The user coefficient A accepts
0 through 1.5 mm. The file contains the three equations and their
limits. `Ripple.json` also works with the sheet script's `--source`.

The 20 mm cylinder has a flat base, a nominal 6 mm rim and a 7.2 mm
centre crest. The 32 × 32 span top met the requested 0.05 mm tolerance
with a pre-trim position bound of 0.038771 mm. The kernel reported
one sound shell and three faces. The measured volume was 1,886.955726
mm³ against 1,886.955878 mm³ from the disk integral. At A = 0.5 mm
the volume became 1,885.788981 mm³. Undo and redo restored both results.
IGES and STEP imports preserved volume and topology without warnings.
The STL had 189,554 triangles, one closed shell, Euler characteristic 2
and 0.0083% relative volume error. The first profile in `ripple-01/`
had an IGES edge warning. See [Circular ripple](SolidCraft_Runtime_Laws_Learnings.md#circular-ripple).

### Eleven complete crests and membrane mode (3,3)

Use the paths in the reproduction section. Both examples also write
height maps of the actual STL with `--audit`.

```powershell
py -B examples/compiled-laws/ripple_box.py "$work/ripple-box-next" --cli $cli --audit
py -B examples/compiled-laws/membrane_33.py "$work/mode-next" --cli $cli --audit
py -B examples/compiled-laws/membrane_33.py "$work/mode-box-next" --cli $cli --box --audit
```

| Result | Rectangular ripple | Circular membrane |
|---|---|---|
| Location under `../law-d983-run/` | `ripple-box/RippleBox.sc` | `mode-33/Membrane33.sc` |
| Roof | 16 joined XYZ patches | One XYZ patch |
| Maximum reported position bound before trimming | 0.018914 mm rounded up | 0.032899 mm rounded up |
| Faces / edges / vertices | 21 / 48 / 29 | 3 / 3 / 2 |
| Volume in mm³ | 10,558.300449 | 2,199.114858 |
| Independent reference in mm³ | 10,558.295110 | 700π |
| STL triangles | 247,198 | 134,322 |

Each is one sound shell with no findings. Fresh design, IGES and STEP
reopens matched the original topology and volume. Each STL had one
closed, consistently oriented shell with Euler characteristic 2.

The [block](examples/compiled-laws/ripple_box.py) has eleven complete
crests at the test radii, plus the central peak and clipped corner arcs.
`Rings.json` records heights on 23 alternating circles sampled at 360
angles each. The outermost crest was tested at 19.137 mm.

The [membrane](examples/compiled-laws/membrane_33.py) has internal
nodal radii 4.902085 and 7.499710 mm. The sampled approximation error
against J₃ was below 0.0001 mm at 10,001 radii before fitting. The
maximum discrepancy across 18 exported lobe samples was 0.00157 mm.
Changing A from 4 to 2 reduced area at constant volume. Undo restored
the original area. A scales the Bessel function and is not the peak
height. The sidecar definition can also be used with `runtime_surface.py`.

The additional square version lives in `../law-d983-run/mode-33-box/`
as `Membrane33Box.sc`. The cylinder remains in `mode-33/`. Both use
byte-identical equation definitions. The square is 22 mm wide, with
1 mm minimum margin around the 20 mm pattern. The box reopened as
one sound solid with eight faces, 15 edges, ten vertices and a volume
of 3,371.015927 mm³. Both CAD imports preserved volume and topology.
The STL was one closed shell with 93,160 triangles. The flat border
and all 18 lobe samples passed, with a maximum sampled lobe error of
0.00248 mm. The amplitude edit and undo checks also passed.

## First increment checkpoints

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
$env:PYTHONPATH = "$work/xyz-client"
$cli = "$work/appcheck/debug/solidcraft-cli.exe"
$eval = "$work/latitude/release/examples/runtime_law.exe"
cargo +1.100.1 build --manifest-path solidcore/Cargo.toml --locked --release -p cad-geom --example runtime_law
py -B examples/compiled-laws/runtime_demo.py "$work/runtime-next" --evaluator $eval --cli $cli --audit
```

With `--case lid --bulge 2` the script builds just the sheet and box
with a 2 mm central bulge. The supported amplitude is 0 through 5 mm.
The [Python script](examples/compiled-laws/runtime_demo.py) generates
the JSON examples used by the [Rust evaluator](solidcore/crates/cad-geom/examples/runtime_law.rs).
The lid uses the [graph.v1 contract](SolidCraft_Runtime_Laws_Plan.md#p4a--one-editable-graph).
The audit adds a rectangular cut through the curved lid, then edits the
upstream equation coefficient and checks the rebuilt solid.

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
toolchain and an external Cargo target directory.
