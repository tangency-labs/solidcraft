# Compiled law surfaces

The local geometry module is [cad_geom::law](../../solidcore/crates/cad-geom/src/law.rs).
A developer can evaluate a chart, inspect its derivatives and interval bounds,
or fit a closed solid. The SolidCraft feature saves the versioned recipe,
centre, span counts and operation in the timeline. Rebuilding calls the
Rust formula. SolidCore operates on polynomial B-spline faces. Distances,
intersections and Booleans therefore refer to the fit. IGES and STEP are
also fitted representations. Keep the .sc design for formula edits.

## Reproduce on Windows

From the repository root, use a fresh output directory. The commands below
assume a working pinned Rust installation and Python 3.10 or newer.

```powershell
$env:CARGO_BUILD_JOBS = '2'
$env:CARGO_TARGET_DIR = Join-Path (Resolve-Path ..) 'law-build'
py -B examples/compiled-laws/reference.py
cargo +1.100.1 test --manifest-path solidcore/Cargo.toml --locked -p cad-geom --lib law:: -- --nocapture
cargo +1.100.1 test --manifest-path solidcore/Cargo.toml --locked --release -p cad-geom --test law -- --nocapture
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:CARGO_INCREMENTAL = '0'
cargo +1.100.1 build --locked -p solidcraft-kernel-solidcore --example compiled_law --example law_operations
$exe = Join-Path $env:CARGO_TARGET_DIR 'debug/examples/compiled_law.exe'
py -B examples/compiled-laws/exchange.py $exe ../law-results
$ops = Join-Path $env:CARGO_TARGET_DIR 'debug/examples/law_operations.exe'
py -B examples/compiled-laws/probes.py $ops ../law-results
```

Use `--case T1` with exchange.py for a single case. Each process writes
its exchange files once and reads the bytes back. The separate probes.py
requires all case directories. It runs a new process for each import and
each modelling operation. The two groups can run separately with
`--group exchange` and `--group model`. Inspect the logs on a nonzero
exit. The probes check warnings, topology and volume. They do not bound
exchange drift or demonstrate native law queries.

## Command and timeline

The following example creates T1 at the origin. Set the command ID to
`timeline.redefine` for an edit and pass the complete new command parameters
as shown in the generated edit.json. The run script's Prepare mode generates
both command files for each case and needs only Python.

```json
{
  "commands": [{
    "command": "solid.law_surface",
    "params": {
      "name": "LawT1", "body_name": "BodyT1", "operation": "new",
      "center": [0, 0, 0], "spans": [96, 64],
      "recipe": {
        "family": "torus.v1", "major": 30, "minor": 10,
        "amplitude": 3, "n": 7, "m": 2, "phase": 0
      }
    }
  }]
}
```

For S1, use `{"family":"sphere.v1","radius":25,"amplitude":5,"k":5,"phase":0}`
and omit spans. S4 uses the same fields with family `latitude.v1` and adds
`"elevation":3,"bands":5`. A torus requires both counts divisible by four.
Sphere charts use equal counts. Total span count is limited to 65,536.
The count controls resolution. No accuracy is implied for a custom recipe.

```powershell
.\examples\compiled-laws\run-law-showcase.ps1 -Mode Prepare -OutputDirectory ..\law-commands
```

## Data and units

[cases.json](cases.json) holds torus rows in major radius, minor radius,
amplitude, n, m, phase order. S0 through S3 use radius, amplitude, k, phase. S4 appends elevation amplitude and band count.
Lengths are millimetres and angles are radians. The ring domain is periodic
in both coordinates from zero to 2π. Sphere chart IDs 0 through 5 correspond
to +X, −X, +Y, −Y, +Z, −Z on the square [−1,1]².

The default grid uses 96 × 64 spans on each torus and 32 × 32 per sphere
chart. The torus has 16 faces and the sphere has six. Double interior knots
preserve C1 continuity inside each face. The adapter pairs opposite edges
by chart identity and copies the canonical boundary row after a distance
check. Chart joins have positional continuity and a sampled normal check.

The release integration test checks the nine fixtures. It inserts the
double knots with outward rounding, encloses control displacement from
sewing and compares each span with the formula on the same domain.
It interpolates the residual on a 4 × 4 grid and bounds its Bernstein
coefficients plus the interpolation remainder using interval fourth
partials. The test subdivides proof boxes without changing any knots.
It also checks that the derivative cross product points outward on every
box. These checks concern the fitted control nets before export. They are
separate from the four-point samples in the unit tests.

## Adding a family

1. Give the recipe a new stable serde family tag. Reject unknown fields.
   Bound dimensions, frequency and chart IDs before constructing a Chart.
2. Define the closed domain and outward chart frames. Express the coordinates
   once using Scalar operations. New scalar operations need implementations
   for f64, Jet and Ivl, including invalid denominators and outward rounding.
3. Test analytic values and partial derivatives independently. Jet stores
   actual second derivatives. Use the saddle test as an open-patch example.
4. Specify matching subdivision counts and edge directions at every chart
   transition. Verify regularity, joins and interpolation error before
   treating fitted patches as suitable for sewing. The adapter consumes
   controls in increasing u, then increasing v, with the loop running
   along positive u first.
5. Supply independent volume and integration references for closed families.
   Extend the fixture reader and exchange checks. A new family also needs
   native dispatch and document integration before it can be edited in CAD.

## Direct reference STL

The separate law_reference example samples the compiled chart rather than
the fitted CAD body. It writes a binary STL in millimetres and refuses to
overwrite a file. Use the case directories and recipes from exchange.py.

```powershell
cargo +1.100.1 build --manifest-path solidcore/Cargo.toml --locked -p cad-geom --example law_reference
foreach ($id in 'T1','S1','S4') {
    $dir = "../law-results/$id"
    $recipe = Get-Content "$dir/recipe.json" -Raw
    & "$env:CARGO_TARGET_DIR/debug/examples/law_reference.exe" $recipe "$dir/$id.stl"
}
py -B examples/compiled-laws/check_stl.py ../law-results T1 S1 S4
```

The byte checker validates length, orientation, edge pairing, vertex links,
connectivity, Euler characteristic and signed volume. It does not test
self-intersections or slicer compatibility.

## S4 elevation

S4 adds 3 cos²(λ) cos(10λ) mm to S1 at latitude λ. The implementation uses
the Chebyshev recurrence for T₅(1 − 2z²) on unit height z, multiplied by
1 − z². The displacement and its first tangent derivatives vanish at the
poles. The reference integral evaluates the cosine of latitude directly.

## Independent IGES audit

For each quadrilateral patch export, keep model.igs in the case directory
or give the file the case name.

```powershell
py -B examples/compiled-laws/check_iges.py ../law-results/T1/model.igs ../law-results/S1/model.igs
```

The checker reads SolidCraft's type 186 shell and its oriented edge uses.
It expects unit-domain, unit-weight bicubic patches. It integrates the
oriented flux from the file's control points over all spans and checks the
volume against the independent reference. It also compares the type 126
edge controls with both surface boundaries and samples the angle between
the incident normals. This restricted reader does not replace
reopening the model in SolidCraft or prove absence of self-intersection.
