# Compiled mathematical surfaces for SolidCraft

**Implementation brief for a coding agent · Windows · Rust · B-rep modelling and 3D printing**  
Target checkout: `C:\Git\jmsolid\solidcraft`. Use the checkout supplied by the owner if different.  
Prepared 30 December 2026. The local revision and its build configuration govern the implementation.

## Your assignment

Implement a developer-extensible family of parametric surfaces in the local SolidCraft source tree. A developer writes a mathematical function once in Rust, compiles it into the application and can then vary its parameters from a SolidCraft command, a Python session or a saved design. The first two families are a helically modulated torus and a spherical surface with smooth harmonic lobes. Build **real, editable, closed B-rep solids**. Deliver examples that the owner can reopen in CAD and slice for printing.

Do the implementation, run the builds and tests, generate the models, inspect the results and stage the changes. A design proposal or a standalone mesh generator leaves this assignment unfinished. Work through the stages in order, using the exit checks to catch regressions early. Continue through the final verification and Git handoff without waiting for routine decisions.

### What the owner should be able to do

1. Build the local desktop app and CLI. Open a blank design, run the supplied Python demo and see a rippled torus in a live viewport.
2. Change the amplitude, winding numbers and phase, regenerate, undo and redo. Save the design, close the application, reopen it and edit the parameters again.
3. Repeat with a lobed sphere. Inspect the seams, rotate the solid, take a section, measure it and perform a Boolean operation.
4. Export both models as **IGES manifold solids**, STEP, 3MF and binary STL. Reopen the actual files in fresh sessions and see a report of the measured errors and topology. Open the meshes in a slicer where available.
5. Add a third compiled formula by following a short developer guide, without rewriting the fitting, topology, export or command infrastructure.

### Delivery milestones

| Milestone | Required evidence |
|---|---|
| M0 · Local baseline | Commit, dirty-file inventory, active backend, build paths, stock primitive and exchange test |
| M1 · Evaluation | Generic Rust surface contract, derivatives through order two, analytical and adversarial tests |
| M2 · Construction | Both shape families as closed B-reps, shared boundaries, quantified approximation and valid topology |
| M3 · Native integration | Retained definitions, native evaluation, transformations, persistence, modelling operations and tests |
| M4 · User workflow | Editable command, headless and live Python demos, local desktop and CLI builds |
| M5 · Exchange and print | Eight reference designs, IGES and STEP round trips, validated 3MF/STL files, images and measurements |
| M6 · Handoff | Reproducible test runner, documentation, final regression results and explicit Git staging audit |

**Report the highest actually completed milestone and any gaps by stage.** A fitted B-rep driven by a saved formula is a valuable intermediate deliverable. Describe it as such if kernel operations still see only the fit. Full native support requires proving that the retained definition is used by the appropriate kernel queries. Keep the working intermediate route available while completing that integration.

**Fast route through this document.** Start with the checkout and build in Stage 0. The equations, fixture table and independent Python check are in Stage 1. Stages 2–5 cover kernel engineering. Stages 6–9 exercise the application through to printing. Stages 10–12 cover regressions, the results archive and Git. On a resumed run, compare the current Git state with the last report and repeat the last passing check before continuing.

### Scope and working rules

- This is private local development. Do not publish, contact maintainers, open an issue or PR, commit, push, upgrade the checkout or switch the user's branch without a separate request.
- Preserve existing work and staged changes. Never clean, stash, reset or restore someone else's edits. Record pre-existing failures before changing the affected area. Keep a running list of files you create and edit.
- **Run `git add` for every newly created project file** as you finish it. Stage your changes to tracked project files too, with mixed changes handled by hunk. Stage only explicit paths. Stage 12 gives the audit.
- Keep disposable build products and generated model packs outside the source tree. Put repeatable generators, small reference inputs, tests, required fixtures and permanent documentation in the repository. Give the owner the actual generated files as well.
- Use safe, deterministic Rust and the existing numerical, error, naming, cancellation, licensing and layering conventions. Read local instructions before coding. Keep kernel code portable to the targets the repository supports.
- No runtime Rust compilation, arbitrary expression parser, executable content in designs, Python callbacks in a numerical loop or new parallel modelling engine. Preserve the established command workflow. A new GUI formula editor, a separate C++ port and implicit surfaces such as gyroids are outside this first release.
- If blocked, record the precise failing command, diagnostic, smallest reproduction and remaining work. Fix causes within scope. Continue independent stages and preserve verified artefacts. Do not turn off validation or change tolerances to manufacture a pass.

## Stage 0 — Establish a reproducible baseline

### 0.1 Inspect the checkout before editing

Use PowerShell in the supplied checkout. The examples assume a native Windows build. Adapt executable suffixes and paths if the environment differs. Check the exit status of every native command. PowerShell's normal error preference alone does not catch every failing executable.

```powershell
Set-Location 'C:\Git\jmsolid\solidcraft'
$ErrorActionPreference = 'Stop'
$root = (git rev-parse --show-toplevel).Trim()
if ($LASTEXITCODE -ne 0) { throw 'No source checkout' }
$rev = (git rev-parse --short=12 HEAD).Trim()
$out = Join-Path (Split-Path $root -Parent) ("law-surface-results\" + $rev + "-" + (Get-Date -Format yyyyMMdd-HHmmss))
New-Item -ItemType Directory -Path $out -ErrorAction Stop | Out-Null
git status --short --branch --untracked-files=all
git diff --name-status
git diff --cached --name-status
git submodule status
git ls-files '*AGENTS.md' '*CONTRIBUTING.md' '*rust-toolchain*'
rustup show active-toolchain
rustc -Vv
cargo -V
Get-Command python,solidcraft,solidcraft-cli -All -ErrorAction SilentlyContinue
```

Save the initial status, staged paths and hashes of the index entries you may touch in the run directory. Read local `AGENTS.md`, contribution notes, the relevant files under `.agents/skills/`, kernel rules, CI workflows, manifests and recent history of touched modules. Check available disk, target directory, system dependencies, compiler/linker and toolchain pin. Respect local job limits. Avoid global environment changes.

### 0.2 Identify the real implementation path

The public project is transitioning between kernel architectures. Its contribution guide directs major new kernel features towards **scx**. Some builds use vendored **SolidCore**, and a dependency on a neutral scx data-model crate alone does not establish which kernel evaluates a body. Trace an actual stock primitive and an actual procedural surface in this checkout. Do not infer the backend from an old directory name, legacy SMLib terminology or a package listing.

```powershell
$metaText = cargo metadata --format-version 1 --no-deps
if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed' }
$meta = ($metaText -join [Environment]::NewLine) | ConvertFrom-Json
$meta.workspace_root
$meta.target_directory
$meta.packages | Select-Object name,manifest_path
cargo tree -p solidcraft-cli --edges normal | Select-String 'kernel|solidcore|scx-|smlib'
git grep -n -E 'solid\.(torus|sphere|box)|file\.export|file\.export_step' -- crates apps
git grep -n -E 'KeptDefinition|DefinitionRef|ProceduralSweep|NetScope|procedural_definition|carry_definition' -- solidcore
git grep -n -E 'scx[_-](surface|make|brep|check)|kernel-api|face_definition' -- crates apps Cargo.toml
git grep -n -i -E 'law.surface|equation.surface|parametric.surface|formula.surface|equation.curve' -- crates solidcore
```

A search returning no matches is a discovery result. Adjust the paths, search renamed symbols and inspect nested workspaces. Produce a short map of **actual file, type, function and caller** for each row before coding.

| Area | Trace end to end |
|---|---|
| Command and feature | Registry → schemas → typed input → timeline storage → rebuild → result and naming |
| Geometry | Application kernel interface → selected adapter → operation → surface definition and B-spline net |
| Construction | Existing primitive and fitted patch → edges, p-curves, loops, shells, check and record conversion |
| Queries | Position, jets, normals, boxes, projection, intersection, classification, measurement and meshing |
| Persistence | Save, cache miss, uncached replay, record conversion, transform, split and reverse |
| Exchange | Native IGES/STEP writers and readers, 3MF/STL exporters, CLI paths, error propagation |
| Python | Schema generation, environment selection, headless launch and connection to a running desktop |

**Backend decision.** If scx is actually wired into the build and its sources are in scope, use its existing procedural definitions, patch bounds, body constructors, checkers and exchange facilities. If the local default is SolidCore, use its supported path for this private implementation. Keep new geometry in the kernel or its approved maths crates, with a small application adapter. Prefer a backend-independent feature description that can later be carried to scx. If a dependency is external and immutable, use existing public construction interfaces for the fitted milestone. Never patch Cargo's registry cache or point a committed manifest at a private absolute path. Record any separate upstream work needed for native evaluation. Do not abandon the working SolidCraft path to develop against an unused kernel.

On a SolidCore revision inspect `solidcore/docs/definitions-and-certificates.md`, `procedural-sweep.md`, `layers.md`, `validity-and-tolerances.md`, `ssi.md` and `booleans.md` in that directory. Investigate the retained-definition pattern on a B-spline before adding a new top-level surface kind. Look for existing dual numbers, intervals, Taylor enclosures, spline interpolation and validation code. Reuse working implementations.

### 0.3 Build and exercise the unmodified tree

Confirm flags against local help and manifests. Run the equivalent checks if names changed. Use the pinned lockfile when supported. If it cannot be honoured, diagnose the cause before changing dependencies.

```powershell
function Invoke-CheckedNative {
    param([string]$Exe, [string[]]$ArgList)
    & $Exe @ArgList
    if ($LASTEXITCODE -ne 0) { throw "$Exe $ArgList failed with $LASTEXITCODE" }
}
Invoke-CheckedNative cargo @('build','--locked','--release','-p','solidcraft-cli','-p','solidcraft')
$cli = Join-Path $meta.target_directory 'release\solidcraft-cli.exe'
$gui = Join-Path $meta.target_directory 'release\solidcraft.exe'
Get-Item $cli,$gui
Invoke-CheckedNative $cli @('commands','--id','solid.box')
Invoke-CheckedNative $cli @('commands','--id','file.export')
Invoke-CheckedNative $cli @('commands','torus')
Invoke-CheckedNative $cli @('commands','sphere')
```

For a target triple or custom profile, read Cargo's compiler-artifact executable paths instead of guessing. Capture the relevant existing test groups before editing. Make a blank-document box of 20 × 30 × 40 mm using the command schema. Require one closed solid, volume 24,000 mm³ and area 5,200 mm². Run a native sphere and ordinary torus as controls wherever available. Save the box as `.sc`, IGES and STEP, close and reimport. Record whether `run --out` supports each extension or whether the registered export command is needed. This isolates installation, working-directory and existing writer problems from law-surface defects.

**Exit check** — Preserve the backend map, build logs, tool versions, exact test filters and baseline measurements. Resolve failures that prevent meaningful testing. Never use the Anaconda `solidcraft.exe` launcher as a substitute for the rebuilt desktop executable.

## Stage 1 — Freeze the contract and reference shapes

Use millimetres, radians and a right-handed model frame. Store lengths and phases with the repository's unit conventions. Set the centre at the origin and the longitudinal axis along +Z in fixtures. A placement is a separate transform. Use integer frequencies and finite scalar inputs. Reject fractional frequencies before integer conversion. Support negative cross-sectional winding. Make the selected ranges explicit in schemas and errors.

### 1.1 Modulated torus

For $u,v\in[0,2\pi]$ identify each pair of opposite sides. Define

$$
q=nu+mv+\phi,\qquad \rho=r+A\cos q,
$$

$$
S(u,v)=((R+\rho\cos v)\cos u,\ (R+\rho\cos v)\sin u,\ \rho\sin v).
$$

Here $R$ is the major radius and $r$ the mean minor radius. Require $r>|A|$ and $R>r+|A|$ with a positive margin appropriate to the kernel tolerance. This keeps the tube radius positive and the whole ring clear of the axis. Each meridional section is a positive radial graph, so the definition is embedded. A fitted net still needs its own checks. Use $n\ge1$ and integer $m$ including zero for the first version. If adding $n=0$, supply its own volume reference including resonant cases.

For derivatives let $e_r=(\cos u,\sin u,0)$, $e_t=(-\sin u,\cos u,0)$, $e_z=(0,0,1)$, $b=\cos v\,e_r+\sin v\,e_z$, $c=-\sin v\,e_r+\cos v\,e_z$. Then $S=R e_r+\rho b$ and

$$
S_u=(R+\rho\cos v)e_t+\rho_u b,\qquad S_v=\rho_v b+\rho c.
$$

$$
\begin{aligned}
S_{uu}&=-(R+\rho\cos v)e_r+2\rho_u\cos v\,e_t+\rho_{uu}b,\\
S_{uv}&=(\rho_v\cos v-\rho\sin v)e_t+\rho_{uv}b+\rho_u c,\\
S_{vv}&=(\rho_{vv}-\rho)b+2\rho_v c.
\end{aligned}
$$

Use $\rho_i=-Aq_i\sin q$ and $\rho_{ij}=-Aq_iq_j\cos q$ with $(q_u,q_v)=(n,m)$. The outward orientation satisfies $(S_u\times S_v)\cdot b=\rho(R+\rho\cos v)>0$. Check these independent expressions against the generic evaluator. At T1's $(0,0)$ the position is $(43,0,0)$, $S_u=(0,43,0)$, $S_v=(0,0,13)$ and $S_{uv}=(-42,0,0)$.

**Independent volume.** Integrate the tube's radial coordinate $s$ from 0 to $\rho$ using the Jacobian $s(R+s\cos v)$. Averaging over $u$ for nonzero integer $n$ removes the cosine term after integration in $v$. Thus

$$
V_T=2\pi^2R(r^2+A^2/2).
$$

At $A=0$ the area is $4\pi^2Rr$. For the section $z=0$ the outer and inner radii are $R+\rho(u,0)$ and $R-\rho(u,\pi)$. Test both. The origin is outside, the point $(R,0,0)$ is inside and $(R+r+|A|+1,0,0)$ is outside.

### 1.2 Modulated sphere without a singular longitude at the poles

Use a smooth real sectoral spherical harmonic, scaled to a maximum magnitude of one. For a unit direction $d=(x,y,z)$ define

$$
h_k(d)=\operatorname{Re}\{e^{i\phi}(x+i y)^k\},\qquad
S(d)=(R+A h_k(d))d,\qquad k\ge 2.
$$

In longitude $u$ and colatitude $\theta$, this is $h_k=\sin^k\theta\cos(ku+\phi)$. The power of sine is essential for smoothness at both poles. Require $R>|A|$ with a kernel margin. The radius is everywhere positive, so the solid contains the origin and intersects every outward ray once.

Evaluate the real and imaginary parts by repeated complex multiplication on generic real scalars. Begin at $(a,b)=(1,0)$ and update simultaneously to $(ax-by,ay+bx)$ exactly $k$ times, then take $a\cos\phi-b\sin\phi$. Bound $k$ before looping. Do not recover longitude with `atan2` in the production evaluator. For independent tests use the angular expression away from poles and the known pole limits.

**Recommended atlas.** Use six regular cube-face charts to avoid collapsed pole edges. For $s,t\in[-1,1]$ set $p=N+sU+tV$, $d=p/\|p\|$. The table has $U\times V=N$ in every row. The normalisation denominator is at least one.

| Chart | N | U | V |
|---|---|---|---|
| +X | +X | +Y | +Z |
| −X | −X | −Y | +Z |
| +Y | +Y | −X | +Z |
| −Y | −Y | +X | +Z |
| +Z | +Z | +X | +Y |
| −Z | −Z | −X | +Y |

Generate the 12 shared sides and 8 corners from integer cube coordinates. Pair each edge by its sorted endpoints, carrying the local direction separately. Adjacent chart derivatives use different bases. Compare positions, oriented normals and derivatives after the chart transition, never raw partials by index. Check the normal against the radial direction, including the centres of ±Z. At S1, +X maps to $(30,0,0)$, −X to $(-20,0,0)$ and the poles to $(0,0,\pm25)$.

**Independent volume.** Let $D_k=\prod_{j=1}^k 2j/(2j+1)$. Integrating the cube of the radius over the unit sphere and dividing by three gives

$$
V_S=\frac{4\pi R^3}{3}+2\pi R A^2 D_k.
$$

The linear and cubic harmonic terms average to zero in longitude and $\int h_k^2\,d\Omega=2\pi D_k$. At $A=0$ the area is $4\pi R^2$. The equator has radius $R+A\cos(ku+\phi)$. A nonzero phase rotates the unphased shape by $-\phi/k$ around Z. This is a useful orientation test because volume alone cannot detect a phase error.

### 1.3 Required fixture matrix

Freeze these identifiers and parameters in machine-readable data shared by the runner and documentation. Compute expected volumes from independent test code using the formulae above. Numbers below are rounded cross-checks in mm³. In the torus rows the symbols are $R,r,A,n,m,\phi$. In the sphere rows they are $R,A,k,\phi$.

| ID | Shape | Parameters in order | Reference volume | What this catches |
|---|---|---|---:|---|
| T0 | Plain torus | 30, 10, 0, 7, 2, 0 | 59217.626407 | Analytic reduction and seams |
| T1 | Seven-wave twisted torus | 30, 10, 3, 7, 2, 0 | 61882.419595 | Main showcase, mixed derivative |
| T2 | Three-lobed tube | 34, 10, 3.5, 5, 3, π/6 | 71224.000160 | Nonzero phase and odd section order |
| T3 | Opposite twist | 30, 10, 3, 7, −2, 0 | 61882.419595 | T1 reflected across the XY plane |
| S0 | Plain sphere | 25, 0, 5, 0 | 65449.846950 | Native sphere comparison |
| S1 | Five-lobed sphere | 25, 5, 5, 0 | 66900.510224 | Main showcase, opposite radii differ |
| S2 | Rotated tri-lobe | 25, 6, 3, π/4 | 68034.928905 | Phase sign, orientation, pole smoothness |
| S3 | Eight-lobed sphere | 25, 4, 8, 0 | 66202.668984 | Higher-frequency fitting and meshing |

Also test one torus with $m=0$, amplitude sign reversal versus adding $\pi$ to phase, and a frequency at the supported resource limit. For T0 and S0 run both the ordinary primitive path and a test that forces the generic construction. A special case for zero modulation must never hide defects in the generic pipeline.

### 1.4 Standalone check of the reference numbers

Run this standard-library Python check before comparing any kernel measurements. The quadrature grid is sized for these eight fixtures only. It verifies the volume targets independently of the CAD implementation. It does not validate a body. Keep the independent formulas separate from production source and use the shared fixture data in the permanent runner.

```python
"""Independent volume references in mm^3. No SolidCraft import."""
import math as M

def torus(R, r, A):
    return 2 * M.pi**2 * R * (r*r + A*A/2)

def sphere(R, A, k):
    D = M.prod(2*j/(2*j+1) for j in range(1, k+1))
    return 4*M.pi*R**3/3 + 2*M.pi*R*A*A*D

# Integrate the swept radial volume with an independent periodic grid.
def tube_integral(R, r, A, n, m, phase, N=101):
    step = M.tau/N
    def term(i, j):
        v = j*step
        q = r + A*M.cos(n*i*step + m*v + phase)
        return R*q*q/2 + M.cos(v)*q**3/3
    return step**2 * M.fsum(term(i, j) for i in range(N) for j in range(N))

# dOmega = du dz for unit-sphere height z. Use Simpson in z.
def radial_integral(R, A, k, phase, N=1024, L=61):
    def row(j):
        z = 2*j/N - 1
        a = A * (1-z*z)**(k/2)
        weight = 1 if j in (0, N) else (4 if j % 2 else 2)
        return weight * M.fsum((R+a*M.cos(k*i*M.tau/L+phase))**3
                               for i in range(L))
    return M.fsum(row(j) for j in range(N+1)) * (2/N)/3 * (M.tau/L)/3

def compare(label, reference, integral):
    if not M.isclose(reference, integral, rel_tol=1e-10, abs_tol=1e-7):
        raise ValueError((label, reference, integral))
    print(f"{label}  {reference:.6f}  integral={integral:.6f}")

for i, p in enumerate([(30,10,0,7,2,0), (30,10,3,7,2,0),
                       (34,10,3.5,5,3,M.pi/6), (30,10,3,7,-2,0)]):
    compare(f"T{i}", torus(*p[:3]), tube_integral(*p))
for i, p in enumerate([(25,0,5,0), (25,5,5,0),
                       (25,6,3,M.pi/4), (25,4,8,0)]):
    compare(f"S{i}", sphere(*p[:3]), radial_integral(*p))
```

**Exit check** — Add passing tests for the independent reference calculations and a failing regression for the missing construction or command. Confirm the relevant tests were actually selected. Use the fixture data for every later stage.

## Stage 2 — Build an extensible compiled evaluator

1. Model a surface recipe as plain, versioned data with a stable family ID, validated parameters, units, domain, periodicity, chart identity, bounded accuracy settings and placement. Keep the recipe separate from transient evaluation scratch, derived nets and document IDs.
2. Implement a statically dispatched formula interface over a suitable scalar type. Use an enum or the backend's existing definition mechanism for persistent dispatch. Dispatch once per evaluation or batch. A generic method alone cannot be used as a Rust trait object. Keep the inner formula monomorphised where practical.
3. Expose position-only, first-order and second-order evaluation plus conservative enclosure over a parameter box. Return typed errors for nonfinite results, invalid domains, singular frames, budget exhaustion and unsupported operations. Distinguish a valid position from a failed normal.
4. Provide a documented registration path for a new compiled family, including stable ID, recipe validation, chart transitions, derivatives, enclosure, reconstruction and required tests. A raw function pointer or closure is insufficient on disk.
5. Prove extensibility with a third test-only formula. Use $S(u,v)=(u,v,u^2-v^2)$ on $[-1,1]^2$ in numerical test units. Check $S_{uu}=(0,0,2)$, $S_{uv}=0$, $S_{vv}=(0,0,-2)$ and a regular normal. Run it through the same single-patch fitter and bounds checks. It is an open patch and must never be reported as a closed solid.

The following pseudocode illustrates responsibilities. Align names, ownership, result types and visibility with the actual backend. Implement working Rust in the checkout.

```rust
// Concept only. Scalar must support the actual operations and checked domains.
trait CompiledPatch {
    fn domain(&self) -> Domain;
    fn point<T: Scalar>(&self, u: T, v: T) -> Result<[T; 3], GeometryError>;
    fn enclose(&self, cell: UvBox) -> Result<PatchBounds, GeometryError>;
}

struct Jet2<T> {
    value: T,
    du: T, dv: T,
    duu: T, duv: T, dvv: T,
}
```

### Differentiation checks

Use existing multivariate jets where possible. Otherwise implement the minimal missing operations using the repository's scalar conventions. The six fields above hold actual derivatives. If the kernel stores Taylor coefficients, explicitly convert the diagonal second-order terms by the correct factorial. Seed $u$ with $(u,1,0,0,0,0)$ and $v$ with $(v,0,1,0,0,0)$. Lift constants to the scalar type.

- For $h=f g$, check $h_{uv}=f_{uv}g+f_u g_v+f_v g_u+f g_{uv}$.
- For $h=F(f)$, check $h_{ij}=F''(f)f_i f_j+F'(f)f_{ij}$. Cover sine, cosine, reciprocal, square root and normalisation. Fail safely on a box that straddles an invalid denominator. Refine where a smaller box can resolve it.
- Test constants, $u v$, $u^2 v^3$, $\sin(3u-2v)$, the saddle, the torus derivative equations, and sphere chart derivatives. Exercise all four chart corners, boundary midpoints, pole centres and asymmetric interior locations.
- For an independent spherical derivative test, use $p=N+sU+tV$, $L=\|p\|$, $d_s=(U-d(d\cdot U))/L$ and the corresponding $d_t$. Differentiate the complex power analytically along that direction. Compare all components with the generic result.
- Cross-check with central differences over several step sizes on regular interior points. For the mixed derivative use the four signed corners divided by $4h_u h_v$. Check the convergence region before cancellation dominates. Finite differences are a diagnostic, never the production derivative or sole oracle.
- Test equality of positions and derivatives at both periodic endpoints. For a change of variables apply the full second-order chain rule, including second derivatives of a nonlinear map. Test a reversed parameter, a swap and unequal scaling explicitly.

**Exit check** — No per-sample heap allocation in the elementary formula path. Position-only and jet evaluations agree. The third formula does not require changes to the generic fitter. If a backend asks for derivatives above order two, supply them where required or return a clear supported-order error before using them.

## Stage 3 — Construct fitted patches and prove the error

### 3.1 Separate three different tolerances

Use the local kernel's validity rules and units. Set the following **initial engineering targets** for the supplied 40–100 mm examples. Where a kernel operation needs a tighter bound, satisfy the tighter contract. Never grow modelling or sewing tolerances to consume a poor fit.

| Quantity | Initial target | Evidence |
|---|---:|---|
| Absolute position and ordinary first partials at analytical checkpoints | $10^{-10}$ after scaling by a representative magnitude of at least 1 | Component-wise absolute plus relative check |
| Second partials at analytical checkpoints | $10^{-9}$ on the same scaled basis | Independent formulas, including mixed terms |
| Shared boundary and p-curve lift | Within the kernel's local edge/vertex allowance | Edge error record plus traversal of both incident faces |
| Formula to fitted CAD surface | ≤ 0.005 mm maximum per patch | Global bound with proof status and separate observed maximum |
| Normal mismatch across intended smooth fitted joins | ≤ 0.1° for the examples | Both sides, away from invalid normals, plus corner checks |
| STEP/IGES change from exported B-rep | ≤ 0.005 mm additional distance | Two-way geometry checks, units, topology and warnings |
| Final 3MF/STL distance from the law | ≤ 0.05 mm for the showcase meshes | Budget CAD and mesh errors together, including output precision |
| Volume relative to analytical solid | ≤ 0.1% for CAD, ≤ 0.5% for printing meshes | Per file, plus a stricter kernel target where one exists |

The derivative checks use each derivative's own characteristic scale and physical units. Include an absolute floor for expected zeroes. Normal and volume limits are independent regression checks. Positional error alone does not imply either. Classify every result as exact identity, proved bound, numerical enclosure or sampled observation, according to the evidence. Log the requested limit and actual maximum. Do not relax a failing limit silently.

### 3.2 Make a small deterministic fit first

1. Fit the saddle and the two unmodulated controls before T1 and S1. Reuse existing interpolation, knot insertion, endpoint constraints, NURBS evaluation and patch splitting. A polynomial tensor-product B-spline with unit weights is sufficient for the initial general fit.
2. Split the torus into regular macro-patches, initially four sectors in each direction or the subdivision used by the local torus constructor. Give the sphere its six charts. Keep topology small by refining knot spans inside a face wherever practical.
3. Start with a resolution informed by frequency. A practical seed is eight intervals per oscillation in each relevant periodic direction, rounded up to align with macro boundaries. For the sphere refine by chart variation, including narrow features near edges. A seed does not certify a fit.
4. A useful reference construction is a bicubic Hermite patch from corner values, both first partials and the mixed partial. On a cell of widths $a,b$, convert derivatives to local coordinates with factors $a,b,ab$. For example the first interior Bézier control is $P_{11}=S+aS_u/3+bS_v/3+abS_{uv}/9$ at the low-low corner. Reverse the corresponding signs at high ends. Test a nonsquare cell. Use the backend's existing higher-order construction if better suited.
5. Restrict adjacent patches to a canonical edge partition. Reuse identical edge controls, knot vectors and weights, reversing their order as needed. Propagate a split to neighbours or insert matching knots. Avoid T-junctions, unmatched rows and fitting two versions of one edge.
6. Match transverse derivatives in a common frame. On the cube atlas a transition can mix the edge tangent and the cross derivative. Shared point rows give positional continuity only. Apply existing geometric tangent constraints or refine to the stated normal limit and record the measured continuity class.
7. Bound or test the fitted Jacobian and orientation on every cell. A small pointwise distance can still hide a fold. Reject folded patches or unresolved self-intersections. Preserve deterministic ordering and stable macro-face identities as knot counts change.

### 3.3 Certify and refine

Use the existing kernel proof machinery. A useful fallback for a regular rectangular cell is to enclose the residual $E=S-B$ using a common parameter map. For each Cartesian component $j$, let $M_{uu,j},M_{vv,j}$ bound the absolute second partials of the **residual** on a cell of widths $a,b$. Bilinear interpolation gives

$$
\sup |E_j| \le \max_{\text{four corners}} |E_j|+
  a^2 M_{uu,j}/8+b^2 M_{vv,j}/8.
$$

This follows by applying the one-dimensional linear-interpolation remainder in each direction with nonnegative interpolation weights. Take an outward-rounded Euclidean norm of the three component bounds. Enclose corner errors, arithmetic and basis evaluation, including any map and trigonometric rounding. Split at knots or other smoothness breaks first. Use validated ranges or a Taylor model of the residual to reduce interval overestimation. This test requires bounds across each whole cell. Four sampled Hessians do not establish them.

- First subdivide the **proof domain** when an enclosure is loose. Refine the **actual spline** if the geometry is inadequate. Track these counts separately. Recompute certificates on affected spans and shared sides after edits.
- Use deterministic queue ordering, positive weights, finite domains, bounded frequency, checked size arithmetic, caps on spans, controls, proof boxes, bytes and subdivision depth, and the kernel's cancellation mechanism. Check before allocation. Include the offending family, chart, cell, limit and best achieved bound in a refusal.
- Use conservative analytic bounds to sanity-check boxes. The torus fits within $|x|,|y|\le R+r+|A|$ and $|z|\le r+|A|$. The sphere fits in a ball of radius $R+|A|$. Include approximation and rounding allowance in acceleration structures. Tighten locally for useful pruning.
- Validate independently with a deterministic off-grid sequence, extrema, boundaries and points on both sides of knots. Include a deliberately aliased coarse fit that agrees at its nodes but misses an oscillation between them. Require refinement or refusal. A dense sample may disprove a certificate, never prove it.
- If a local development mode permits estimated fits, label them explicitly, keep them out of the certified path and do not pass a required proof gate with them.

**Exit check** — For each family save patch counts, degrees, knot spans, proof status, worst cell, estimated versus established errors and total work. Tightening the target must meet the new bound or return a controlled error. Budget exhaustion leaves the document unchanged.

## Stage 4 — Assemble and validate the closed B-rep

1. Reuse the existing body builder. Define each macro-face's domain, orientation and four constraints. The torus wraps in both directions. Canonicalise each periodic vertex or edge by integer lattice identity before evaluating it. Do not key topology by rounded spatial coordinates.
2. Construct each common vertex and 3D edge once. Associate two directed uses and the correct parameter-space curves on the incident faces. For untrimmed rectangular patches these are constant-parameter lines in the appropriate local domains. Account for reversed parameter ranges and any nonlinear reparameterisation.
3. For native definitions, ensure that the edge curve, both lifts and the endpoint tolerances obey the actual geometry contract. If using a spline edge proxy, bound its gap to the law. At chart corners check **all** incident uses. Treat coincident-but-disconnected edges as a defect.
4. Build oriented loops, faces, one closed shell and one material region using the local solid constructor. Validate before insertion. Check every face's orientation by representative surface normals, then the signed volume. Never take its absolute value to hide a reversed shell.
5. Run the strongest normal model checker, including intersections and gaps where available. Verify a connected orientable 2-manifold, a single cyclic link at each vertex, opposite uses per edge, no open boundaries, slivers, duplicate sheets, self-intersections or zero-length edges.
6. For a quadrilateral cell decomposition of the torus with $p\times q$ faces expect $V=pq$, $E=2pq$, $F=pq$ and $\chi=0$. For six sphere faces expect $8-12+6=2$. Check genus 1 and 0 respectively after subdivision and exchange. For merged periodic faces or faces with holes, use the correct cell decomposition or an independently validated tessellation before computing Euler characteristic.
7. Check point containment at the reference points, both sides of selected regular normals and a far exterior point. Distinguish the on-boundary state. Measure area, volume, centroid and bounding boxes. The k-fold sphere and n-fold torus fixtures with order greater than one have zero transverse centroid. Check rotational symmetry using off-axis samples.

**Exit check** — All eight fixtures yield a single positive-volume solid in the kernel. Inspect open-boundary and self-intersection reports explicitly. Keep the defective-geometry tests too. Removing an edge use, reversing a face or perturbing a boundary beyond tolerance must make the validation fail.

## Stage 5 — Retain the law and test real modelling operations

### 5.1 Prove which surface is being evaluated

Follow the backend's procedural surface pattern. In an applicable SolidCore checkout investigate `SurfaceKind::BSpline` with a retained definition, `KeptDefinition`, `DefinitionRef`, scope-controlled evaluation and parameter maps. In an scx checkout inspect `scx_surface::Procedural`, its definition and patch enclosures. These are investigation leads. Do not assume the two APIs or their proof policies are interchangeable.

1. Keep a single authoritative formula recipe and its chart mapping. Link it to the fitted net, tolerance and proof provenance. Validate the representation on construction, transformation, conversion and readback.
2. Audit every dispatch path in the Stage 0 map. Cover evaluation and derivatives, normal, bounding box, projection, classification, section, intersection, mass properties, tessellation and exchange. Document which queries use the law, which consume a bound and which operate on a fitted export. Respect the actual backend's scope semantics.
3. Build a deliberately coarse but valid test net with an interior witness at which its position differs measurably from the law. In a strict evaluation scope require the formula value. A permissive scope may use the net only under the applicable bound. Use a test hook or counters as well as coordinate checks. Repeat after save/load, body-record conversion and subdivision. A flag saying “procedural” is insufficient evidence.
4. Test subdomains, knot insertion, reparameterisation, U/V swap, reversal and rigid placement. For uniform scale $s>0$, lengths and absolute distance bounds scale by $s$, area by $s^2$ and volume by $s^3$. Check reflected orientation where supported. For an unsupported affine transform implement a typed refusal or an explicit documented conversion with a new error bound. Never retain a stale law after a geometry-changing edit.
5. Assess the precise status of any edits that replace the procedural face. Provide an explicit “bake to fitted B-rep” operation or documented path if needed. An implicit downgrade during rebuild, save, transfer or Boolean operations is a defect.

### 5.2 Test intersectors with known answers

- Section T1, T2 and S1 at $z=0$. Expect two closed curves for each torus and one for the sphere after joining segment endpoints. Compare the polar radii from Stage 1 at off-knot angles. Detect gaps, repeated loops and missed branches. Repeat after a rigid transform of both body and plane.
- A vertical line through the origin misses each torus and intersects the spherical solids at $z=\pm R$. A line through the torus tube at a suitable offset must hit. Independently verify each contact against the defining law, including its parameter domain.
- Project points displaced a small distance along known normals at regular, separated locations. Check distance, stationarity, domain and the expected local foot. Include a seam and a cube corner. Where symmetry produces several minima, accept the documented set of valid minimisers.
- **Boolean with known volume.** Cut S1 by a 2 mm radius sphere wholly inside it, centred at the origin. Expect the original volume less $32\pi/3$ mm³, one material body and a cavity. Verify the new interior shell orientation and that the origin is outside the material. Repeat with the cutter centred at $(30,0,0)$ in T1, strictly inside its minimum tube radius of 7 mm.
- **Boolean with intersecting faces.** Cut S1 with a box covering its positive Z half, with the cutting face at $z=0$ and other faces beyond all extents. The harmonic is even in Z, so the retained volume is exactly half. Require one planar cap region with the predicted outline and a valid solid. The cube chart boundaries should not become cracks. Also run a transverse cut of T1 away from its macro seams and validate the result.
- Test disjoint operands, exact tangency and a small perturbation on both sides. Check the kernel's documented convention for tangent contacts. A controlled diagnostic is required for unsupported degeneracies. Never accept an empty successful result for a known transverse cut.

**Exit check** — Provide a support table for the operations above for native and fitted modes. Record the actual geometric witness and test name demonstrating retained-law evaluation. Any necessary fallback is visible to the caller.

## Stage 6 — Implement the editable SolidCraft feature

1. Mirror the closest existing solid-primitive command. Register a command with a complete input and output schema, documented units, parameter limits, defaults and stable errors. A suggested ID is `solid.law_surface`. Use local naming conventions. Use separate typed family payloads or separate commands if that fits the schema generator better. Leave existing token meanings and defaults alone.
2. Resolve parameters once in the feature layer, invoke the active kernel through its interface, and insert the validated body transactionally. Default to a new body. Keep placement, component ownership, naming and selection conventions. Programmatic use must remain headless and dialog-free.
3. Record the family and formula version, original parameters or supported parameter expressions, placement, fitting policy and accuracy in the timeline. Preserve the formula even for the fitted milestone. A generated mesh, cache key or list of control points alone cannot rebuild a parametric feature.
4. Integrate with existing edit controls for primitives or a minimal family-specific panel. Expose radii, amplitude, applicable frequencies, phase and accuracy. Label angular units. Reuse UI controls, previews, cancellation and translation rules. Ensure the panel and command share validation. Provide a direct documented edit command for scripting.
5. Give macro-faces deterministic names based on family, chart/sector and boundary role. Keep names stable when the fit changes resolution. Test a downstream reference across an amplitude edit. If the topology genuinely changes, remap deterministically or report the unresolved reference.
6. Implement save and reload, old-design compatibility and any required format declaration, including `crates/doc/src/format/pending/` where applicable. Version the mathematical meaning of the recipe. Unknown versions, invalid data or an untrusted stale certificate must trigger the appropriate rebuild, revalidation or explicit refusal.
7. Test clean-cache and warm-cache replay in fresh processes. Change the amplitude from 3 to 0 and back on T1. Change $k$ on S1. Verify geometry, timeline, downstream feature, undo/redo and reopened editability. Test an invalid edit, cancellation and resource exhaustion, verifying the old body, selections and undo stack survive.

**Proposed command example** — This describes the requested behaviour. Replace it in the final examples with JSON accepted by the built binary, as verified by the command schema and an executed test.

```json
{
  "commands": [
    {
      "command": "solid.law_surface",
      "params": {
        "family": "modulated_torus",
        "major_radius": 30.0,
        "minor_radius": 10.0,
        "amplitude": 3.0,
        "n": 7,
        "m": 2,
        "phase_rad": 0.0,
        "fit_tolerance_mm": 0.005,
        "body_name": "T1_twisted_torus"
      }
    }
  ]
}
```

```json
{
  "commands": [
    {
      "command": "solid.law_surface",
      "params": {
        "family": "harmonic_sphere",
        "radius": 25.0,
        "amplitude": 5.0,
        "k": 5,
        "phase_rad": 0.0,
        "fit_tolerance_mm": 0.005,
        "body_name": "S1_five_lobes"
      }
    }
  ]
}
```

**Exit check** — Rebuild both binaries. Inspect `commands --id` for every new command. Execute the checked-in recipes through the CLI, measure the resulting solids and demonstrate editable native designs in the rebuilt desktop app.

## Stage 7 — Provide Python and Windows workflows

Generate bindings through the checkout's supported workflow. Check the local generator, its input binary, its output policy and the command registry. Never hand-edit generated bindings. Use the project's expected environment or a private virtual environment outside the checkout. Verify any generated changes belong to this change before staging.

```powershell
$env:SOLIDCRAFT_CLI = $cli
$env:SOLIDCRAFT_NO_DOWNLOAD = '1'
Invoke-CheckedNative cargo @('xtask','python')
Invoke-CheckedNative python @('-m','venv',(Join-Path $out 'venv'))
$py = Join-Path $out 'venv\Scripts\python.exe'
Invoke-CheckedNative $py @('-m','pip','install','-e',(Join-Path $root 'python'))
Invoke-CheckedNative $py @('-c','import solidcraft as sc; print(sc.__file__); print(sc.find_cli())')
```

Use the project's supported alternative if any command differs. Check the resolved CLI path **programmatically** against the binary just built. Use an isolated working directory. Do not name any example `solidcraft.py`. On this machine the Python launcher and the installed CAD application can both be named `solidcraft.exe`. Avoid PATH lookup in the demos.

Deliver two exercised examples and a Windows launcher with a headless default.

- **Headless.** Open `sc.headless()` explicitly. Create each of the eight examples in an independent empty design. Use generated typed methods and test `d.call` by command ID as a second route where supported. Measure, save, verify results and close owned sessions using the supported API, including exception paths.
- **Live desktop.** Launch the newly built desktop executable by full path with `--control 7878` on loopback, then connect using `sc.connect("127.0.0.1:7878")`. Check port availability and application identity first. If the port belongs to an existing session, use another free loopback port and pass it consistently. Never modify or close an unrelated open design. Poll readiness with a bounded timeout and a benign query.
- Include a demo that places T1 and S1 side by side in a fresh design, for example at X = −50 mm and +50 mm. Fit the viewport and leave the session available when invoked interactively with `python -i`. Show an amplitude edit and an undo/redo. Name the bodies explicitly.
- Provide a one-command entry point for the owner, such as `.\run-law-showcase.ps1 -Mode Live`, plus a second invocation for automated headless verification with a selectable output folder. Resolve paths relative to the script or Cargo metadata. Check exit codes and propagate a failed validation to the caller. Supply the exact tested invocations in the project's README for this feature.

**Exit check** — Prove both demos used the new command and locally built binaries. If the agent has no interactive desktop, run the headless suite, include a tested automated UI scenario wherever supported and record the unverified live step explicitly.

## Stage 8 — Save and reopen all eight models

### 8.1 Required run products

Create a fresh directory per ID under the external run directory. For example, T1 should have the following products.

| File | Purpose |
|---|---|
| `T1.recipe.json` | Replayable command input used for the build |
| `T1.sc` | Editable design with retained feature parameters |
| `T1.iges` or `T1.igs` | Real IGES manifold solid, using the local writer's supported suffix |
| `T1.step` | STEP solid, with the actual application protocol recorded |
| `T1.3mf` and `T1.stl` | Unit-aware print model and binary STL with millimetre convention documented |
| `T1.iso.png`, `T1.top.png` and `T1.section.png` | Images from the actual model, with a useful scale and readable section |
| `T1.metrics.json` | Bounds, validity, volume, errors, reimports, warnings and pass/fail per format |

Repeat for T0–T3 and S0–S3. Also save the two-body showcase separately. Preserve all eight individual solids for slicing. Deliver a summary Markdown report, machine-readable manifest and a ZIP of the generated models, pictures, recipes and reports. Exclude build tools, environments and caches. Verify the archive can be listed and extracted and the expected products are present.

### 8.2 Exercise the real exporter

Run the following pattern after confirming the local options. Implement a driver with equivalent checks so the test suite runs unattended. In this example the driver has already copied the verified recipe to the case directory. Use the actual registry ID and writer parameters.

```powershell
$id = 'T1'
$caseDir = Join-Path $out $id
$base = Join-Path $caseDir $id
Invoke-CheckedNative $cli @('run',"$base.recipe.json",'--save',"$base.sc",'--results','--json-out',"$base.build.json")
Invoke-CheckedNative $cli @('eval',"$base.sc",'--json-out',"$base.native.json")
Invoke-CheckedNative $cli @('run','--in',"$base.sc",'--out',"$base.step")
Invoke-CheckedNative $cli @('run','--in',"$base.sc",'--out',"$base.iges")
Invoke-CheckedNative $cli @('run','--in',"$base.sc",'--out',"$base.3mf",'--chord','0.025')
Invoke-CheckedNative $cli @('run','--in',"$base.sc",'--out',"$base.stl",'--chord','0.025')
Invoke-CheckedNative $cli @('snapshot',"$base.sc",'--view','iso','--out',"$base.iso.png")
Invoke-CheckedNative $cli @('snapshot',"$base.sc",'--view','top','--out',"$base.top.png")
Invoke-CheckedNative $cli @('snapshot',"$base.sc",'--view','iso','--section','z=0','--out',"$base.section.png")
```

- If the CLI extension dispatcher omits IGES, call the verified `file.export` command in a fresh session with that design open. Check both `.iges` and `.igs` if advertised. If this revision lacks a usable writer, identify and integrate the appropriate existing in-scope exchange facility. Document any genuine blocker and still deliver STEP and mesh products. **An absent IGES solid is an incomplete requirement.**
- For IGES, require an actual manifold solid representation. Inspect the writer's entity report or parse directory entries and references. In a conventional IGES 5.3 manifold B-rep expect a type 186 solid referencing a type 514 shell, with faces, loops, edges and vertices. Verify spline surfaces where appropriate. A text search for “186”, a collection of unrelated surfaces or a renamed STEP file cannot pass. Report if a receiving system needed sewing or healing.
- Use the normal project writer first. Where available, repeat one torus and one sphere with the alternate writer/reader as an independent cross-check. Respect the project's licensing and tool rules. Preserve authoring files unchanged on failed export. Test unwritable output and an existing unrelated destination in a scratch directory.
- Ensure every run writes fresh nonempty files. Parse the output or reopen it. Never accept a file left over from an earlier run. Disable permissive error flags. Record exit status, time, file size and warnings, including import tolerances, substitutions or lost metadata.

### 8.3 Reopen the exported bytes

1. Close the authoring session. Open each file in its own new process or isolated design through the actual reader. Use the CLI only for formats its local input parser accepts. Use `doc.open`, the relevant insertion command or integration tests of the real reader otherwise. Ensure cold imports exercise the parser rather than a persisted model cache.
2. For `.sc`, verify the parameters and formula version, editability and successful uncached replay. For STEP and IGES expect portable fitted geometry with design history absent. Do not require them to preserve a Rust formula. Check one connected closed CAD solid, correct genus, orientation, placement, millimetre scale and bounds. Compare volume and area. Face splits or reordered entity IDs alone are not errors.
3. Measure bidirectional geometric error with independent off-grid sampling and closest-point checks on the trimmed faces. Include points near boundary curves and knots and at chart vertices. Report maximum, RMS, sample count, worst location and projection failures. Test imported-to-original as well as original-to-imported to catch extra or missing geometry. Where available use certified two-sided bounds. Report sampled results honestly.
4. Add error budgets across representations. A 0.005 mm law-to-net bound plus 0.005 mm net-to-exchange allowance permits at most 0.010 mm combined deviation by the triangle inequality when both distances are proved. Check the final mesh error separately. Account for binary STL rounding and unit conversion.
5. Independently evaluate the torus implicit residual from a model-space point using cylindrical radius $w=\sqrt{x^2+y^2}$, $u=\operatorname{atan2}(y,x)$, $v=\operatorname{atan2}(z,w-R)$ and $\sqrt{(w-R)^2+z^2}-\rho(u,v)$. For the sphere compare radial length with the expected radius along its unit direction. Undo placement first. These residuals give correspondence checks. They are not generally signed closest distances.
6. Repeat the known section and containment checks on reimported CAD solids. Save a comparison image for T1 and S1. A successful parser returning a mesh or disconnected sheets fails the CAD round trip.

**Exit check** — All 8 native reopens, 8 IGES imports, 8 STEP imports and 16 print-mesh readbacks have individually recorded outcomes. The test runner returns failure if any required file is missing or invalid.

## Stage 9 — Validate the printing meshes and inspect the shapes

Use the actual exported bytes. Build the checks into the reproducible runner. Reuse a project-approved mesh reader and checker. When practical use a second independent reader or a slicer to check interoperability.

1. Parse the 3MF package, units, build items, transforms and actual instances. For binary STL verify record lengths, finite coordinates and the expected triangle count. STL is unitless. Document that numeric coordinates are millimetres and confirm the dimensions after import.
2. Check connectivity on the assembled mesh. For STL, reconstruct adjacency using exact repeated coordinates first. If a weld tolerance is necessary, record it, justify it from output precision and measure the original gaps. Reject cracks masked by a broad weld or automatic repair.
3. Require one connected component, a single cyclic vertex link, exactly two oppositely directed uses of every undirected edge, expected Euler characteristic, positive signed volume and no degenerate or duplicated triangles. Test for triangle self-intersections including improper contacts between neighbouring triangles. Recompute geometric normals from positions.
4. For each mesh compare the bounds, volume, topology and two-way distances against the CAD model and formula. Include triangle interiors and edge midpoints. Vertices alone can all lie on the surface of a poor mesh. Compare at least two chord settings on T1 and S1 and report triangle count and error.
5. Inspect top, isometric, section and close-up seam views. Look for unintended ridges at chart boundaries, a closed torus hole, inverted strips, faceting and flattened lobes. Use the T1/T3 mirror pair to check handedness. Save a contact sheet or an indexed image gallery generated from the actual runs.
6. If a local slicer is available and permitted, load T1 and S1 in both formats. Slice a copy at a recorded layer height, for example 0.20 mm, without repair first. Inspect first contact, intermediate islands, overhangs and the final layers. Record slicer version, units, support settings and warnings. Do not send a job to a printer.
7. Preserve the original mathematical solids. Rounded objects can have poor bed contact. Optionally supply separate, clearly labelled flat-base demonstration copies made by a planar cut and a rigid translation to Z = 0. Verify a positive planar footprint, a closed solid and the resulting meshes independently. Never use these copies for the original analytical volume checks.

**Exit check** — Express results separately as CAD-valid, mesh-valid, slicer-verified and physically printed. Claim only the levels actually tested. No physical print is required.

## Stage 10 — Stress the feature and run the regressions

### 10.1 Adversarial and metamorphic tests

| Test | Required result |
|---|---|
| $r=\lvert A\rvert$, $R=r+\lvert A\rvert$, $R=\lvert A\rvert$ for a sphere, or dimensions just beyond collapse | Typed refusal before creating a body |
| Parameter slightly inside the allowed margin, tiny and large scale variants | Valid and measured, or a justified scale/precision refusal |
| NaN, infinity, negative lengths, nonpositive tolerance, missing/unknown family, unknown recipe version | No panic, partial body, giant allocation or misleading success |
| Fractional frequency, integer overflow, extreme phase, extreme frequency and malicious saved counts | Validate at all entry points, including record deserialisation and direct Rust API |
| Budget reduced below one required refinement or cancellation partway through | Deterministic failure, prompt cancellation and no partial edit or stale certificate |
| Identical recipe run repeatedly, warm and cold cache, serial and supported parallel modes | Same geometry, stable naming and normalised results |
| $A=0$, $A\mapsto-A$ with phase shifted by $\pi$, $2\pi$ phase shift | Analytical primitive or equivalent geometry as appropriate |
| T1 ↔ T3 under Z reflection, S2 under the predicted phase rotation | Geometric correspondence and correct outward orientation |
| Translation, rotation, positive scale and round-trip inverse placement | Transform laws hold within declared tolerances |
| Deliberately corrupted net, wrong parameter map or unsupported record version | Recompute and prove, or reject explicitly |
| Refinement at one periodic side and one three-chart corner | Adjacent sides remain watertight and valid |
| Old example documents and unrelated stock solids | Rebuild and export as before |

Use direct Rust tests for nonfinite inputs that valid JSON cannot encode. Add seeded property tests spanning at least 100 admissible parameter combinations per family for evaluation and boundary invariants. Include a smaller bounded set of complete builds in routine CI and run a larger local sweep with logged seeds. Save each failure's recipe and minimise it before fixing. Put accepted regressions in the appropriate corpus or existing area suite. Do not enlarge a frozen legacy list.

### 10.2 Cost and determinism

Benchmark release builds with the same machine and toolchain. Compare ordinary primitives and forced generic controls, T1, T2, S1 and S3. Measure scalar evaluation, full jets, proof, fitting, shell creation, rebuild, tessellation, export and reimport separately. Log sample counts, allocation observations where supported, control counts, proof subdivisions, maximum working set and triangle counts. Warm up once, report medians from several runs and distinguish process startup from repeated evaluation.

Track counts alongside timings. Explain unexpected growth. Eliminate repeated work at shared sides or unnecessary full-jet evaluation on point-only paths. Bound cache size and invalidate on any relevant recipe or tolerance change. Do not introduce platform-specific fast maths that invalidates interval bounds. Compare canonical data and measured results when file timestamps or container ordering prevent byte-level equality.

### 10.3 Required build and test passes

Start with the smallest relevant tests at each stage. Rebuild after fixes. Finish with the actual local equivalents of the following checks. Run commands from the correct workspace. Prefer repository wrappers where they enforce additional checks. Keep logs outside the checkout, including exact commands, working directories, exit codes, test counts, durations and any ignored tests.

```powershell
# Application workspace. Confirm xtasks and profiles in this revision.
Set-Location $root
Invoke-CheckedNative cargo @('fmt','--all','--','--check')
Invoke-CheckedNative cargo @('xtask','layers')
Invoke-CheckedNative cargo @('xtask','test')
Invoke-CheckedNative cargo @('test','--profile','ci','-p','solidcraft-cli','--test','naming_corpus')
Invoke-CheckedNative cargo @('build','--locked','--release','-p','solidcraft-cli','-p','solidcraft')
Invoke-CheckedNative cargo @('xtask','ci')
```

```powershell
# If vendored SolidCore is a separate workspace, verify it there as well.
Push-Location (Join-Path $root 'solidcore')
try {
    Invoke-CheckedNative cargo @('fmt','--all','--','--check')
    Invoke-CheckedNative cargo @('clippy','--workspace','--all-targets','--','-D','warnings')
    Invoke-CheckedNative cargo @('test','-p','solidcore')
    Invoke-CheckedNative cargo @('check','-p','solidcore','--target','wasm32-unknown-unknown')
} finally {
    Pop-Location
}
```

Additionally run the actual touched kernel, conversion, ops, record, tessellation, exchange, engine, Python and UI tests. Include local scx equivalents where applicable. Run the touched kernel goldens comparison and rig cases according to the local instructions, including explicitly selected ignored cases. Confirm each filter runs the intended cases. Check schema generation, format compatibility, localisation, static lints and WASM for changed paths. Do not call a filtered zero-test result a pass.

After the final source change, rebuild and rerun the complete eight-model generation and validation workflow on the final binaries. Reproduce any new failures against the unmodified baseline without disturbing the owner's tree. Distinguish pre-existing failures, infrastructure limitations, actual regressions and unsupported features. Leave unresolved failures visible in both runner status and report.

## Stage 11 — Package durable examples and evidence

Deliver the following in the repository, using its preferred locations and naming conventions.

- Production changes, unit and integration tests, minimal reusable fixtures and any required compatibility declarations.
- A local Python showcase and a tested Windows launch script with explicit executable selection. Include a fast two-shape smoke mode and a complete eight-shape validation mode.
- A developer guide illustrated by the saddle evaluator. List every step and exact source location needed to add a new compiled definition, including dispatch, domain, bounds, edge identification, serialization, schema and tests.
- A user guide with exact build commands, live and headless invocation, options, valid ranges, units, command JSON, import/export workflow and limits. Explain native law versus fitted exchange geometry in plain language.
- An implementation note listing the active backend, changed layers, fitting algorithm, proof assumptions, error policy, performance data, useful failures and remaining limitations. Keep large machine-specific logs in the external results pack.

Use one row per fixture and per representation in the run report. The following headings are a minimum.

| ID / format | Body kind and count | Genus | Volume / reference / relative error | Distance / evidence type | Validation and warnings | Result |
|---|---|---|---|---|---|---|
| T1 / IGES | Fill from fresh import | Measured | Measured | Both directions | Reader and repair status | PASS, FAIL or BLOCKED |

Attach the command log, toolchain and OS, Git base revision, pre-existing changes relevant to the build, final changed-file inventory, backend/version, binary hashes, tolerance settings, deterministic seeds and paths to the generated files. Distinguish failures from tests never run. Include snapshots of T1, S1 and the two-body showcase. Ensure all links in the report are relative to the extracted results pack where possible.

## Stage 12 — Git staging and final handoff

**Mandatory. Run `git add` on every new project file you created.** Include modules, test fixtures, recipes, examples, runner scripts, schemas, pending format or localisation records and documentation. Stage intentional changes to tracked source files, too. Keep generated exports, run directories, virtual environments, binaries, build caches and incidental logs outside the repository from the start. If a small generated fixture belongs in the project under its rules, stage it explicitly.

1. Compare the final status against the Stage 0 inventory. Inspect the diff, untracked files and ignored paths for every area touched. Identify any newly created project file accidentally excluded by an ignore rule. Resolve its location or the relevant rule rather than forcing build products into Git.
2. Maintain `$newFiles` and `$ownedTrackedFiles` as arrays of **actual repository-relative paths** from the implementation. The latter contains only files whose changes belong entirely to this task. Review mixed files separately. Use a patch against the original index or careful hunk staging to preserve unrelated staged and unstaged work.
3. Execute and check the staging commands. Repeat per repository if the owner supplied more than one editable checkout. Never use blanket staging, rewrite the existing index or remove other work. No commit or push.

```powershell
Set-Location $root
# Populate both arrays from the actual project-file inventory first.
if (-not $newFiles) { throw 'First populate the new project file inventory' }
$pathsToStage = @($newFiles) + @($ownedTrackedFiles)
foreach ($path in $pathsToStage) {
    if ([string]::IsNullOrWhiteSpace($path)) { throw 'Missing staging path' }
    Invoke-CheckedNative git @('--literal-pathspecs','add','--',$path)
}
foreach ($path in $newFiles) {
    Invoke-CheckedNative git @('--literal-pathspecs','ls-files','--error-unmatch','--',$path)
    Invoke-CheckedNative git @('--literal-pathspecs','diff','--exit-code','--',$path)
}
git diff --cached --check
git diff --cached --stat
git diff --cached --name-status
git diff --name-status
git ls-files --others --exclude-standard
git status --short --untracked-files=all
```

4. Confirm that every new project file appears in the index with its latest contents, every intentional edit is staged, and no unrelated file or hunk was swept in. Compare with the initial staged diff. Explain pre-existing whitespace failures without changing unrelated files. If the index is locked or read-only, diagnose the cause, preserve all changes, and report exactly which paths remain unstaged. Do not claim a successful handoff until verified.
5. Return a concise summary to the owner. Give the exact local commands to build, run the live demonstration and regenerate the verification pack. Link the actual results directory, ZIP, showcase images, T1/S1 IGES and 3MF files, test report and developer guide. State which checks passed, failed or could not run and whether the implementation is fully native or only feature-driven fitted geometry.

### Final acceptance checklist

- [ ] The local CLI and desktop app build and use the intended kernel.
- [ ] A reusable compiled Rust formula drives positions, first and second derivatives and bounds. A third test formula exercises that interface.
- [ ] T0–T3 and S0–S3 are closed solids of the expected genus and volume. Seam, pole, normal and corruption tests pass.
- [ ] Native queries prove retained-law use. Fitted approximations have declared, checked errors. Any missing native behaviour is identified explicitly.
- [ ] Edit, undo, redo, fresh-process reopen, reprojection, sections, intersecting Boolean and cavity tests pass.
- [ ] Both Python workflows use rebuilt binaries. The owner can reproduce the live showcase.
- [ ] Each fixture has a valid IGES manifold solid, STEP, editable `.sc`, 3MF and binary STL. Reimport and mesh verification reports exist.
- [ ] The final release builds, regression suites and eight-case runner have been run. Slicer status is stated separately.
- [ ] The results archive is complete, and all new project files have been explicitly added to Git and verified in the index.

## Public reference map

These links explain the architectural choices in this programme. They follow moving upstream branches. Use the corresponding local files and record the tested commit in the final guide. The proposed formula IDs, test parameters, accuracy targets and launcher names above are design choices for this assignment.

- [SolidCraft contribution guide](https://github.com/tangency-labs/solidcraft/blob/main/CONTRIBUTING.md) and [repository instructions](https://github.com/tangency-labs/solidcraft/blob/main/AGENTS.md) — build, tests, backend direction and boundaries.
- [SolidCore layers](https://github.com/tangency-labs/solidcraft/blob/main/solidcore/docs/layers.md), [definitions and certificates](https://github.com/tangency-labs/solidcraft/blob/main/solidcore/docs/definitions-and-certificates.md) and [procedural sweeps](https://github.com/tangency-labs/solidcraft/blob/main/solidcore/docs/procedural-sweep.md) — geometry, numerical bounds and retained definitions.
- [SolidCore repository instructions](https://github.com/tangency-labs/solidcraft/blob/main/solidcore/AGENTS.md) and [validity and tolerances](https://github.com/tangency-labs/solidcraft/blob/main/solidcore/docs/validity-and-tolerances.md) — validation, invariants and verification.
- [scx architecture](https://github.com/tangency-labs/scx) and [scx surface documentation](https://docs.rs/scx-surface/latest/scx_surface/) — relevant where this backend is actually selected.
- [SolidCraft Python API](https://github.com/tangency-labs/solidcraft/blob/main/docs/python-api.md), [CLI reference](https://github.com/tangency-labs/solidcraft/blob/main/docs/book/src/guide/cli-reference.md) and [file formats](https://github.com/tangency-labs/solidcraft/blob/main/docs/book/src/guide/files.md) — command generation, sessions, exchange and supported file types.

