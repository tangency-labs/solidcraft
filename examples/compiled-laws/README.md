# Compiled surface experiments

The local geometry module is [cad_geom::law](../../solidcore/crates/cad-geom/src/law.rs).
A developer can evaluate a chart, inspect its derivatives and interval bounds,
or stream interpolating cubic patches to a consumer. The adapter example
attempts sewing and file exchange. It is a diagnostic. It does not register
a SolidCraft command or create a retained design feature.

## Reproduce on Windows

From the repository root, use a fresh output directory. The commands below
assume a working pinned Rust installation and Python 3.10 or newer.

```powershell
$env:CARGO_BUILD_JOBS = '2'
$env:CARGO_TARGET_DIR = Join-Path (Resolve-Path ..) 'law-build'
py -B examples/compiled-laws/reference.py
cargo +1.100.1 test --manifest-path solidcore/Cargo.toml --locked -p cad-geom --lib law:: -- --nocapture
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:CARGO_INCREMENTAL = '0'
cargo +1.100.1 build --locked -p solidcraft-kernel-solidcore --example compiled_law
$exe = Join-Path $env:CARGO_TARGET_DIR 'debug/examples/compiled_law.exe'
py -B examples/compiled-laws/exchange.py $exe ../law-results --case T1
```

Omit the case selector to attempt all eight cases in separate processes.
Each process writes its exchange files once and reads the bytes back within
that process. Treat a nonzero exit as a failure and inspect the case log.
Even a zero exit only covers the checks in the example. It does not certify
topology, IGES entity types, seam continuity or symmetric distances.

## Data and units

[cases.json](cases.json) holds torus rows in major radius, minor radius,
amplitude, n, m, phase order. Sphere rows use radius, amplitude, k, phase.
Lengths are millimetres and angles are radians. The ring domain is periodic
in both coordinates from zero to 2π. Sphere chart IDs 0 through 5 correspond
to +X, −X, +Y, −Y, +Z, −Z on the square [−1,1]².

The test grid uses 96 × 64 patches on each torus and 32 × 32 per sphere
chart. Four samples per patch measure positional deviation. These samples
cannot rule out larger errors between them. The interval evaluator encloses
a chart image, not its difference from the cubic fit.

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
