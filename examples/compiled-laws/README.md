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
cargo +1.100.1 build --locked -p solidcraft-kernel-solidcore --example compiled_law --example law_operations --example law_queries
$exe = Join-Path $env:CARGO_TARGET_DIR 'debug/examples/compiled_law.exe'
py -B examples/compiled-laws/exchange.py $exe ../law-results
$ops = Join-Path $env:CARGO_TARGET_DIR 'debug/examples/law_operations.exe'
py -B examples/compiled-laws/probes.py $ops ../law-results
$queries = Join-Path $env:CARGO_TARGET_DIR 'debug/examples/law_queries.exe'
py -B examples/compiled-laws/queries.py $queries ../law-queries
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

## Build the application and Python client

Run these commands at the repository root. They put the CLI, desktop,
generated Python bindings and results outside the checkout. Use a fresh
directory for each modelling run. The PowerShell examples use the pinned
Rust version, the Python launcher and the SolidCore feature. The commands
omit optional renderer assets and use one compiler job to limit memory use.

```powershell
$work = Join-Path (Resolve-Path ..) 'law-local'
$env:CARGO_TARGET_DIR = Join-Path $work 'app'
$env:CARGO_BUILD_JOBS = '1'
$env:CARGO_INCREMENTAL = '0'
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:CARGO_PROFILE_DEV_OPT_LEVEL = '0'
$profileArgs = @('--config','profile.dev.package."*".opt-level=0')
$bin = Join-Path $env:CARGO_TARGET_DIR 'debug'
$cli = Join-Path $bin 'solidcraft-cli.exe'
$env:SOLIDCRAFT_CLI = $cli
$env:SOLIDCRAFT_NO_DOWNLOAD = '1'
cargo +1.100.1 build --locked -p solidcraft-cli --bin solidcraft-cli --no-default-features --features solidcore @profileArgs
$env:PYTHONPATH = Join-Path $work 'client'
New-Item -ItemType Directory -Path $env:PYTHONPATH -Force | Out-Null
Copy-Item -LiteralPath python/src/solidcraft -Destination $env:PYTHONPATH -Recurse -Force
cargo +1.100.1 run --locked -p xtask @profileArgs -- python --cli $cli --out "$env:PYTHONPATH/solidcraft/_generated"
cargo +1.100.1 build --locked -p solidcraft --bin solidcraft --no-default-features --features solidcore @profileArgs
```

The headless run creates each model with a generated command and saves it.
A new process reopens the design, measures it, performs an edit, undo and
redo, checks a failed edit and exports the restored shape at a 0.025 mm mesh
chord setting. S1 also changes harmonic. The pair run uses both the typed API
and the plain command ID. It saves the two-body showcase and reopens it.

```powershell
$out = Join-Path $work 'verified'
.\examples\compiled-laws\run-law-showcase.ps1 -OutputDirectory $out
.\examples\compiled-laws\run-law-showcase.ps1 -Mode Pair -OutputDirectory "$out/Showcase"
py -B examples/compiled-laws/stress.py $cli "$work/stress"
```

Use `-Case S4` and a different output directory to build only the
elevation-modulated sphere. The live launcher opens a new window and
checks the PID of its control endpoint before modifying the design. In
interactive mode the Python session is available as `d`.

```powershell
.\examples\compiled-laws\run-law-showcase.ps1 -Mode Live -BinaryDirectory $bin
```

## Verify and package a headless run

Set `$ops` to the law_operations executable built in the first section.
The independent control generator needs only cad-geom. It does not call
either exchange reader. Check every command's exit status before packaging.

```powershell
$env:CARGO_TARGET_DIR = Join-Path $work 'geometry'
cargo +1.100.1 build --manifest-path solidcore/Cargo.toml --locked -p cad-geom --example law_reference
$controls = Join-Path $env:CARGO_TARGET_DIR 'debug/examples/law_reference.exe'
py -B examples/compiled-laws/verify.py $out $controls $ops
py -B examples/compiled-laws/gallery.py $out
py -B examples/compiled-laws/pack.py $out "$work/SolidCraft-law-surfaces.zip"
```

The readers in verify.py and check_iges.py accept the untrimmed bicubic
subset produced here. They check knot sequences, weights and every control
against the pre-sewing fit. For equal knots the surface displacement is
bounded by the largest control displacement. This is a comparison of the
parsed binary64 values. The adapter separately reopens the actual files,
checking body count, face count, shell count, validity, warnings and volume.

STL vertices are matched by exact coordinate equality. The 3MF reader
requires millimetres and a single object with identity placement. Both
readers check the link of each vertex and opposite edge uses. After those
tests, radial.py checks that the closed mesh projects one-to-one onto the
sphere or the torus of directions. It uses integer predicates on the
binary or decimal coordinates of the file. This self-intersection check
depends on the radial geometry of these examples. A general mesh can fail
this test even when it is embedded. Error measurements pair points on the
mesh with the analytic shape along those directions. They sample vertices,
edge midpoints and triangle centroids. They do not certify the entire mesh.

The pack includes an HTML gallery, measured data, a SHA-256 manifest and
the files for all nine cases. It re-extracts the ZIP and checks every file.
The separate print_iges.py comparison uses an independently tessellated
IGES net. Keep its outputs separate from the application exports.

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

## Combine the verified IGES solids

Run either script at the repository root. Both use the SolidCraft Python
client and CLI built above. They read `verified/T2/T2.igs` and
`verified/S2/S2.igs` in their original positions, check their file hashes
against `verified/manifest.json` and run the B-rep Combine command.

```powershell
py -B examples/compiled-laws/T2_union_S2.py --verified $out --cli $cli
py -B examples/compiled-laws/T2_minus_S2.py --verified $out --cli $cli
```

Without arguments the scripts use the local `../law-d983-run` directory
beside this checkout, including its verified folder, client and CLI.
The default output directory is `booleans` beside `verified`. Use
`--out ../another-run` to repeat a run without overwriting existing files.

The first script saves T2_union_S2. The second saves T2_minus_S2, with
T2 as the target and S2 as the cutting tool. Each saves a SolidCraft
design with the imports and Combine in its history, plus an IGES solid.
Each reopens both files in separate processes and checks the shell count,
topology and volume before writing its JSON report. The input laws are
already fitted in IGES. To change their parameters, edit the original
designs and regenerate the verified set first.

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
