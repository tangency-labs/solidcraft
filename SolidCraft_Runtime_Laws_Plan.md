# SolidCraft runtime laws for curves and surfaces

[Goal](SolidCraft_Runtime_Laws_Goal.md) · [Implementation tracker](SolidCraft_Runtime_Laws_Implementation_Tracker.md) · [Learnings](SolidCraft_Runtime_Laws_Learnings.md)

**Decision proposed for the fork** — Start with one small evaluator for
curves and surfaces. Demonstrate a NACA 0012 profile as the first aerofoil
and a torus with a user-defined tube radius as the first surface.
Reassess after each working example. This document describes planned work.

This extends the [compiled-law programme](SolidCraft_Compiled_Law_Surfaces_Work_Programme.md).
It revisits that programme's exclusion of expression parsing for a single,
versioned mathematical language. Designs remain data. There is no runtime
Rust compilation, executable script, plugin loading or callback into Python.

## What success looks like

**Curve example.** Define a NACA 0012 section by equations at a 100 mm
chord, extrude it, then change the chord and regenerate the solid. Change
the section to NACA 2412 to introduce camber. Loft two sections into a
tapered wing and reopen the design with the governing equations editable.

**Surface example.**
With the same binary, change the tube radius from the T1 expression

```text
10 + A*cos(7*u + 2*v + phase)
```

to a shape that has no corresponding compiled recipe

```text
10 + A*cos(7*u + 2*v + phase) + B*sin(3*u - v)
```

Set the major radius to 30 mm, A to 2 mm, B to 0.6 mm and phase to zero.
The second radius stays between 7.4 and 12.6 mm. Its two integer winding
pairs make it periodic in both directions. Save, reopen, change B, undo,
redo and export a closed IGES solid. Trying B = 20 must leave the previous
solid intact. This one example tests the reason for adding a language.

## Feasibility and limits

| Capability | Assessment | Evidence or deciding experiment |
|---|---|---|
| Evaluate a smooth scalar law and its first and second partials | High confidence | [Patch, Scalar and Jet](solidcore/crates/cad-geom/src/law.rs) already evaluate one formula over numbers, derivatives and intervals. Only the source of the arithmetic changes. |
| Evaluate plane and space curves | High confidence | Bind one parameter t and reuse the scalar operations for each coordinate. Editable equation curves already exist. Preserving joins and bounding fit error are the main integration questions. |
| Display derivative formulas | Feasible with small expressions | Differentiate shared expression nodes on request. Measure node growth before adding a second derivative display. |
| Make a verified fitted solid | Feasible for restricted families | [Fitting](solidcore/crates/cad-geom/src/law/fit.rs) and [sewing](crates/kernel-solidcore/src/law.rs) exist. They currently take compiled recipes. The [fit verifier](solidcore/crates/cad-geom/tests/law/proof.rs) is test code tied to those charts. Generalising and checking it is the largest technical risk. |
| Accept arbitrary XYZ expressions as watertight solids | Defer | A smooth patch can have gaps, folds or self-intersections. Position samples and matching endpoints cannot establish global validity. |
| Use the formula directly inside kernel queries | Separate project | The current adapter constructs B-spline faces. Retaining a law through booleans, transforms and body records belongs to Stage 5 of the compiled-law programme. |

**Automatic differentiation is enough for modelling.** At a point, Jet
propagates the value and the five partials `u, v, uu, uv, vv` by the chain
and product rules. It uses floating-point arithmetic without choosing a
finite-difference step. Hermite fitting needs the mixed partial. A symbolic
derivative instead returns another expression that the user can inspect.
For T1 with A = 3 and phase = 0, the mixed derivative of the radius is
`-42*cos(7*u + 2*v)`. Both routes should agree. Only the numerical route
is needed in the fitting loop.

## Rust library decision

These are candidates from a documentation review. None is in either
workspace lockfile at the baseline. No library has been added or benchmarked.

| Candidate | Where it could help | What to check |
|---|---|---|
| [arael-sym](https://docs.rs/arael-sym/latest/arael_sym/) (MIT) | First choice to try for symbolic display. It parses infix expressions, shares a reference-counted tree, differentiates by variable and prints expressions. | Its automatic simplification can change evaluation order. Keep the tree local to the inspecting thread. Check that all required nodes can be translated without losing source diagnostics. |
| [exmex](https://docs.rs/exmex/latest/exmex/trait.Differentiate.html) (MIT or Apache-2.0) | A compact comparison for parsing and differentiation. The optional `partial` feature returns new expressions, including repeated and mixed partials. | Use strict differentiation with the default operators. The documentation warns about incorrect results with custom operator semantics. Check variable order and unsupported syntax explicitly. |
| [egg](https://github.com/egraphs-good/egg/blob/main/tests/math.rs) (MIT) | Its maths example demonstrates differentiation by rewrite rules. An e-graph could later search equivalent forms for a readable result. | We would supply the language, rules, mathematical preconditions and cost measure. Limit [runner](https://docs.rs/egg/latest/egg/struct.Runner.html) iterations and nodes. Cap output size. Defer until direct differentiation produces a measured readability problem. |

**Small comparison before R3.** In a disposable Rust project outside the
checkout, try the saddle, T1 and the two-wave example with the first two
candidates. Include `ln` and `exp` and check first and second derivatives
with respect to t for curves. Compare `u, v, uu, uv, vv` with analytic answers and Jet at
seams and interior points. Include a repeated product, an unknown function
and an over-depth input. Measure the extra source, dependency tree, node
counts, output length and work needed to bound evaluation. Check licences
of transitive dependencies, the pinned toolchain, wasm and deterministic
results before any adoption. Choose one only if it removes more machinery
than its adapter and safeguards introduce.

For example, replacing `sin(t)*sin(t) + cos(t)*cos(t)` with `1` is useful
on paper. It changes rounding, interval widths and possibly error handling
if evaluating `t` overflowed. Preserve the original validated program as
the authority for geometry and proof. Keep optional rewrites on the
display path.

## Keep the implementation small

1. Start privately under `solidcore/crates/cad-geom/src/law/`. Use safe
   Rust, the existing scalar operations and deterministic trigonometry.
   No new crate, dependency, command, document field or UI in the first two
   increments. Review scope if those increments together approach 500
   production lines. Count tests separately. Keep readable code and split
   the work before adding more syntax.
2. Parse once per formula change into an ordered list of nodes. Each node
   refers only to earlier nodes. Resolve parameter names to fixed slots once.
   Bind a validated set of finite values for each rebuild. Evaluate iteratively
   with bounded scratch space. Measure allocations and stack size with the
   largest interval type. Avoid per-sample parsing or allocating a tree.
3. Keep the language independent of the app. The existing
   [document expressions](crates/doc/src/expr.rs) interpret bare trig
   arguments in degrees. [Equation curves](crates/doc/src/sketch_equation.rs)
   use that document layer. Law coordinates use radians. Resolve design
   units and parameter references once at the document boundary. Do not
   change existing sketch semantics or pull document code into SolidCore.
4. Preserve the small, copyable compiled `Recipe` and its existing tags.
   Give runtime source and bindings a separate owned type. Share the
   mathematical chart mapping and fitting functions through borrowed
   evaluators. Keep the compiled path as an independent regression reference.

### Runtime language

Allow finite decimal literals, ASCII identifiers, parentheses, unary minus,
`+`, `-`, `*`, `sin`, `cos`, `ln`, `exp` and `sqrt`. Require explicit multiplication. Products
bind more tightly than sums, equal binary operators associate left to right,
and unary minus binds most tightly. Reserve function names and the active
coordinates, `t` for curves and `u, v` for surfaces.
Use a decimal point regardless of locale. Reject trailing input. The host
defines the result unit, initially millimetres for a coordinate or radius. Arguments of
trig functions are radians. The natural logarithm `ln(x)` and exponential
`exp(x)` take dimensionless arguments. This first language has no unit
inference. State the input convention explicitly in examples and bind
dimensionless coefficients before evaluation.

Defer division, variable exponents, other roots, conditionals, absolute value,
user functions and loops. Add an operator only with a motivating formula,
domain rules, derivative rules, interval support and rejection tests.

Proposed starting limits are 1,024 source bytes, 256 tokens, 128 nodes,
16 named parameters and 24 nested groups or unary operators. Check limits
before allocating or descending. Cap aggregate evaluation and subdivision
work per build, including retries. Use checked arithmetic and the existing
cancellation path. A short expression can still be expensive. Return a
typed failure with the source range or failing chart and parameter box.
Distinguish an invalid formula from an exhausted proof budget.

## Bounds are part of every law definition

Use the same explicit bounds in the Rust interface, command schema, Python
client, saved design and eventual editor. A curve declares a finite closed
interval for `t`. A surface declares a rectangle for `u` and `v` per chart.
Each editable coefficient declares its value, minimum and maximum. A fixed
constant is a literal or a binding with equal bounds. The following is a
proposed input for a plane curve in millimetres with dimensionless t and a.

```json
{
  "domain": { "t": { "min": 0.0, "max": 1.0 } },
  "parameters": {
    "a": { "value": 0.1, "min": 0.01, "max": 0.25 }
  },
  "coordinates": ["100*t", "5*ln(t+a)"]
}
```

The logarithm argument lies in [0.01, 1.25] for every permitted edit.
For `ln(t)` alone, require a strictly positive t minimum, for example
0.01. Never move an endpoint by a hidden epsilon. Bounds are inclusive,
so a limit of zero admits zero.

1. **Validate inputs before use.** Require finite, strictly increasing
   coordinate bounds and `min ≤ value ≤ max` for every binding after unit
   conversion. Reject missing, extra or reversed bounds. Fixed chart
   families expose their canonical bounds and reject incompatible changes
   that would open a closed solid. Check every query and subinterval
   against the declared domain before any periodic seam mapping.
2. **Validate expressions over the declared ranges.** Before accepting a
   modelling definition, enclose intermediate values over the coordinate
   domain and the full box of allowed parameter values. Each `ln` argument
   needs a strictly positive lower bound. Split inconclusive boxes within
   budget. Refuse a proven violation or an unresolved proof with distinct
   diagnostics naming the offending expression and ranges. Keep pointwise
   checks for floating-point failures. Domain safety alone does not
   guarantee a valid shape or the requested fit accuracy.
3. **Enforce bounds on edits and reload.** Store bounds with the source
   and bindings. Recheck changed bounds, parameter references and formulas
   before accepting them. Reuse a domain proof only for the same law and
   covered ranges. Revalidate the actual geometry on each rebuild. Reject
   out-of-range edits without clamping or losing the last valid body.

| Regression case | Required behaviour |
|---|---|
| `ln(t)` on [0.01, 1] | Accept both endpoints. Reject an evaluation just below the lower bound. |
| `ln(t)` on [0, 1] | Reject the included zero endpoint. |
| `ln((t-0.5)*(t-0.5))` on [0, 1] | Reject the zero at the midpoint despite valid endpoints. |
| `ln(1-u-v)` on [0, 0.4] × [0, 0.4] | Accept. Extending both maxima to 0.5 must fail at the corner. |
| Widen a in the example to [0, 0.25] with its value still 0.1 | Reject the unsafe combination t = a = 0. Preserve the old bounds. |
| Reopen, edit a beyond its maximum, undo and redo a legal edit | Bounds survive every operation. The rejected edit creates no history entry. |

## Incremental deliverables

Each row is a separately reviewable change. Keep the last passing example
usable. A failed gate blocks the dependent row. Record changes, commands,
results and unresolved cases in the run log below.

| Step | Deliverable | Required tests before moving on |
|---|---|---|
| R0 | Record the current compiled baseline and independent reference volumes. | Run the two baseline commands below. Preserve all nine fixtures including S4. |
| R1 | A private scalar parser and evaluator with required coordinate and binding bounds. No geometry changes. | Check precedence, unary signs, decimal parsing, repeated names, rebinding, radians and range checks. Reject unknown names, missing arguments, bad parentheses, implicit products, extra tokens, nonfinite values and every limit at one past the boundary. |
| R2 | Evaluate the same nodes with Jet and the supported interval operations. Demonstrate a saddle and T1, then change the formula without recompiling. | Check all five partials analytically, compare with the compiled chart, verify interval containment and run the full-range domain regressions above. Stop here for a useful mathematical prototype. |
| R2a | Add certified interval support for ln and exp in separate changes. Keep this independent of the polynomial aerofoil example. | Prove endpoint enclosures and check the fourth-order series below. A formula using an unsupported bound may be inspected at a point but cannot enter a certified fit. |
| R2b | Support the principal square root in points, automatic derivatives and interval fits. | Check zero and negative inputs, mixed derivatives, all allowed coefficient edits, a spherical cap and the fourth-order series. |
| R3 | Optional symbolic output for the scalar law. Start with first partials. | Reuse original nodes and memoise each node/variable pair. Bound derived nodes and rendered bytes independently. Compare evaluated derivatives with Jet, including both mixed orders when enabled. An oversized display must leave evaluation usable. No general simplifier. |
| R4 | A torus chart with an expression for the radius. Keep the existing major-radius mapping and 16 sectors. | Admit angular variables only inside sines or cosines of integer linear combinations plus fixed phase. Check both periodic joins before endpoint wrapping. Prove the radius constraints below. Reject fractional windings, bare angles, horn tori and unresolved ranges. |
| R5a | Generalise the shared fitter and proof checker in small changes, starting with unchanged compiled inputs. | Reproduce the nine control nets and existing proof results. Keep independent corruption and aliasing tests. Include interval fourth-order series, which Jet alone cannot supply. |
| R5b | Build the first runtime B-rep through the existing adapter. | Compare T0–T3 with their compiled counterparts. Build the two-wave example, section it and round-trip IGES. Refuse an aliased coarse grid, a reversed patch, a broken seam and a depleted budget without creating a body. |
| R6 | Add a versioned feature through the existing command, schema, document and Python paths. | Test fresh-process reopen, parameter edit, undo/redo, failed edit rollback, unknown versions, malformed files and unchanged old designs. Repeat the T2/S2 union and subtraction with runtime T2 and the existing S2 control. |
| R7 | Extend to radial spheres only after the torus passes. Consider an editor separately. | Use the same scalar evaluator on unit direction components x, y, z across six existing charts. Reproduce S1, then S4. Check all twelve joins, eight corners, both poles and positive radius. |

R3 may be skipped without delaying R4. R6 should persist only the language
version, original source, coordinate domains, ordered bindings with bounds,
host family, placement and fit
settings. Revalidate and rebuild on load. Never trust saved instructions,
derived expressions or cached proof results. Follow the pending format
record and command schema rules. First expose the feature through Python
and the CLI. A graphical editor can follow demonstrated use.

### First review example

The R1 test should show these results without a document or a kernel build.
The illustrative calls describe behaviour and leave the Rust API private.
Use u and v in [0, 2π], A in [0, 3] mm and phase in [−π, π] radians.

| Action | Expected result |
|---|---|
| Parse `10 + A*cos(7*u + 2*v + phase)` once. Bind A = 3 and phase = 0. Evaluate at (0, 0). | 13 mm |
| Rebind A = 1 in the same parsed program. Evaluate at (0, 0), then at (0, π/2). | 11 mm, then 9 mm |
| Parse `10 + A*cos(7*u + )`. | Point to the closing parenthesis and report a missing operand. No partially valid program. |
| Bind an unknown name or omit phase. | Name the bad or missing binding. No implicit zero. |

At R2, test the original T1 formula at a point with nonzero slopes.
With phase = 0, A = 3, u = 0 and v = π/4, the radius is 10 and the
first partials are −21 and −6 mm per radian. The second partials vanish.
At R3, cap the symbolic expansion even for repeated products. Keep the
unsimplified input available so that rewriting zero products cannot mask
an invalid intermediate value.

### Natural logarithm and exponential

**R1 and R2.** Parse both as unary functions. Use the existing
[deterministic maths](solidcore/crates/cad-geom/src/det.rs) for point
evaluation and the [Jet chain rule](solidcore/crates/cad-geom/src/law.rs)
for derivatives. For a scalar argument x, the first two outer derivatives
of exp are both exp(x). For ln they are 1/x and −1/x². R3 can represent
the reciprocal internally with the original positive-domain guard. This
does not require adding general division to the user language.

**R2a.** Both functions are increasing on their domains. Enclose each
endpoint with justified outward error bounds, using range reduction and
a bounded remainder if needed. The existing [interval arithmetic](solidcore/crates/cad-geom/src/interval.rs)
does not supply those two certified functions. Merely padding a rounded
library result by one floating-point step needs an error proof. Compose
the fourth-order interval series using coefficients exp(x)/n! and
(−1)^(n−1)/(n x^n) for ln, for n = 1 through 4.

Reject nonpositive logarithm inputs. If a box overlaps zero, subdivide
within budget and distinguish a proven invalid point from an inconclusive
box. Report overflow, unrepresentable derivatives and exp underflow to
zero explicitly. Never clamp a radius or rewrite `exp(ln(x))` across a
domain error. A positive base raised to a real power can be expressed as
`exp(a*ln(x))`. This expression excludes x = 0, which is why C2 keeps
its polynomial nose parameterisation.

**Focused tests**

- A logarithmic spiral has coordinates `r*cos(t), r*sin(t)` with
  `r = R*exp(b*t)`. Verify speed `r*sqrt(1+b²)` and radius scaling over
  one turn. Test a Gaussian bump `A*exp(-k*t*t)` for narrow features.
- At (0, 0), `ln(1 + u + 2*v)` has gradient (1, 2) and second partials
  (−1, −2, −4) in uu, uv, vv order. For `exp(u + 2*v)` the second
  partials are (1, 2, 4). Exercise nested functions and off-axis points.
- Check ln(1), exp(0), inputs either side of zero, intervals crossing
  zero, tiny positive inputs and exponents ±1000. Compare endpoint
  enclosures with independently derived high-precision reference bounds.

## Curve workstream and NACA aerofoils

**Order of work.** After R2, do C1 and C2 before R4. This gives a small
geometric example without waiting for surface fitting or symbolic output.
C3–C5 are independent of the torus. Finish one increment and its tests
before starting another. Keep the R1–R2 size target unchanged.

SolidCraft already supports [creating and editing equation curves](crates/engine/src/cmd/sketch_equation.rs)
and [refitting them after parameter changes](crates/doc/src/sketch_equation.rs).
Use those paths as the baseline. Preserve existing units, parameter
references, fit point identities and saved designs. Opt into the versioned
law language explicitly. Reuse the existing sketch spline and profile
machinery. Keep [coordinate-file import](crates/engine/src/cmd/sketch_import.rs)
as an independent check. An equation-defined section must regenerate
without a DAT file.

| Step | Deliverable | Required tests before moving on |
|---|---|---|
| C1 | Evaluate C(t) = (x(t), y(t)) or (x(t), y(t), z(t)) on a closed interval. Bind t to the first Jet direction. Expose position, first and second derivatives and interval bounds. | Check a line, circle and helix against analytic positions, speeds and curvatures. Reverse the parameter and verify tangent sign. A stationary point can have a position but no unit tangent. Reject undefined curvature. |
| C2 | Evaluate NACA 0012 from two polynomial branches using only R1 operators. | Check nose tangent and radius, mirror symmetry, trailing gap and exact enclosed area for both trailing-edge conventions below. Test invalid chord and thickness. |
| C3 | Fit the branches into an editable planar sketch and extrude it. | Bound each fitted segment against its own parameter interval. Check both endpoints, orientation, no self-crossings, one profile and one closed extruded body. Reject an under-resolved fit. Edit chord and thickness, undo, redo, reopen and verify downstream references. |
| C4 | Add cambered four-digit sections. Start with NACA 2412. | Compare with published coordinates, test each side of the camber join, verify the offset direction and reject invalid camber locations. A camber edit that changes the segment count must preserve named references or fail atomically. |
| C5 | Use fitted curves in modelling. | Loft two 0012 sections with matched leading and trailing edges. Check volume and orientation. Separately test a 3D helical path in a sweep. Reopen the designs and exchange solids through STEP and IGES. |

**Curve fitting gate.** Start with a proposed 0.005 mm maximum geometric
error for these examples. Leave existing sketch defaults alone. Use a
common parameter correspondence per segment to bound the difference
between the formula and the stored spline in both directions. Subdivide
when inconclusive. A sampled maximum or an exhausted budget cannot pass
this gate. Test a narrow bump between sample stations. Report tangency
and closure separately. Distinguish an open curve, a smooth periodic loop,
and a closed profile with a deliberate corner.

### C3 and C5 — native sketch integration

Use the existing `sketch.equation_curve` and `sketch.equation_curve.edit`
commands. The optional `law` object selects `curve.v1` and supplies local
coefficients. Omitting it during an edit retains the language and bindings.
An explicit null on edit returns to ordinary sketch expressions. The law
form reads coordinates in mm and angles in radians. It has no dependency
on the document unit or similarly named design parameters.

```python
result = doc.call("sketch.equation_curve", x="40*t", y="A*sin(6*t)",
                  start=0, end=1, tolerance=0.005,
                  law={"version": "curve.v1", "parameters": [
                      {"name": "A", "value": 5, "bounds": [0, 10]}]})
```

Start at nine uniform parameter stations. Construct the native fit spline
or 3D wire and check each actual cubic piece over its own interval.
Double the span count until the bound passes or the sketch limit of
500 points is reached. Return the maximum position bound in `deviation`.
On rebuild, recheck the stored point count and reject an invalid result.
A position bound does not prove tangent agreement, absence of crossings
or validity of a downstream solid. Check those separately in examples.

### C2 — remove the nose singularity by choosing the parameter

Use the [NASA four-digit equations](https://ntrs.nasa.gov/citations/19970008124).
Let c be chord in mm, h the thickness fraction and q the normalised
chord station. Set q = t² with 0 ≤ t ≤ 1 on each side. Then √q = t.
The following is mathematical notation. Expand powers by multiplication
or Horner evaluation in the first language.

```text
d = 5 h (0.2969 t − 0.1260 q − 0.3516 q² + 0.2843 q³ − k q⁴)
upper(t) = c (q,  d)
lower(t) = c (q, −d)
```

At t = 0 the derivative is finite and vertical. Traverse the upper branch
backwards, then the lower forwards so the nose tangents agree. Share a
single nose vertex. For h = 0.12 and c = 100 mm the nose radius is
`c (5 h × 0.2969)² / 2 = 1.58669298 mm`.

| Trailing edge | k | Gap at 100 mm chord | Area | 10 mm extrusion |
|---|---|---:|---:|---:|
| Standard thickness law, add a straight closing edge | 0.1015 | 0.252 mm | 822.10 mm² | 8,221.0 mm³ |
| Explicit sharp-edge modification, share the tip vertex | 0.1036 | 0 mm | 817.06 mm² | 8,170.6 mm³ |

Derive area independently by integrating twice the half-thickness over
the chord. Confirm that doubling chord quadruples area. Require the fitted
example's area and volume within 0.1% of the analytic values. Preserve
the sharp corner without a periodic smoothing constraint. For the standard
section and a linear taper from 100 to 60 mm over 300 mm, the expected
loft volume is 161,131.6 mm³. The repository already tests this geometry
through `sketch.insert_airfoil`. Run those regressions unchanged.

### C4 — camber without a general conditional language

For NACA 2412 set m = 0.02, p = 0.4 and h = 0.12. Split at t = √p.
Use a common join point and explicit branch domains. Let a equal p on
the forward branch and 1 − p on the aft branch. Precompute m/a² when
binding parameters. Use the symmetric path directly when m = 0.

```text
mean ordinate  f = m − (m/a²)(q − p)²
mean slope     g = 2(m/a²)(p − q)
unit normal    N = (−g, 1) / √(1 + g²)
upper, lower     = c ((q, f) ± d N)
```

Use `exp(-0.5*ln(1+g*g))` for the positive normalisation factor in
`curve.v1`. This keeps division out of the language and the logarithm
argument at least one. Check one-sided derivatives at p because the
mean line changes second derivative there. Preserve each branch's true
end conditions. Avoid assuming a single smooth spline across that join.

Cross-check the [published NACA 2412 ordinates](https://www.pdas.com/sections45.html).
For a 100 mm chord and standard trailing edge, q = 0.4 gives ordinates
7.8030 and −3.8030 mm to four decimals. At q = 1 the upper endpoint is
approximately (100.0084, 0.1257) mm. This last check catches a purely
vertical thickness offset. Compare the paired normal-offset stations
with the matching table, taking account of rounding. The published table
also gives interpolated ordinates at common x coordinates.

Only the four-digit family is in scope here. Defer five-digit and
six-series sections until these checks pass.

## Individual patch faces for sheets and solids

After R2, develop this path independently of radial solid templates.
Keep geometry in SolidCore and route both front ends through commands.
Begin with a graph over a rectangle. Require a verified regular and
injective mapping for more general patches before making a face.

| Step | Deliverable | Acceptance |
|---|---|---|
| P1 | Evaluate three coordinate laws on a bounded rectangle. Inspect all five partials, normals and boundary curves. | Use the box lid below. Test a nonperiodic endpoint at 2π, reversed orientation, a fold and a zero Jacobian. |
| P2 | Fit a bounded graph and build an open sheet face with consistent parameter curves, 3D edges and vertices. | Check trim orientation and shared endpoints, join two patches into a sheet, trim it and round-trip the sheet. Verify boundary and internal edge use counts separately. |
| P3 | Combine a law-defined face with ordinary planar faces. | Sew the box below. Check topology, volume, sections, Boolean results and a deliberately mismatched edge. Never silently cap a gap. |
| P4 | Deliver curve and patch features through the SolidCraft UI and generated Python commands. | Create and edit from both interfaces, select faces and edges, test preview cancellation, downstream references, save, reopen, invalid edit rollback and exchange. Use the shared UI controls and existing command schemas. |

For the lid use u and v in [0, 1] and coordinates
`(40*u, 30*v, 10 + 16*A*u*(1-u)*v*(1-v))` in mm. With A in [0, 5]
all four boundaries stay at z = 10. The central height is 10 + A.
The polynomial is biquadratic. A bicubic Hermite patch can reproduce it.
With a base at z = 0 the volume is `1200*(10 + 4*A/9)` mm³, exactly
13,600 mm³ at A = 3. Check this before testing a non-polynomial lid.

### P4a — one editable graph

`surface.law_patch` takes a single versioned `law` in the active
component's coordinates. This first version uses x = u and y = v
in mm, so the projection onto the xy plane is one-to-one. Both ranges
are mandatory, finite and strictly increasing. Each of at most 16 local
coefficients has a name, value and inclusive bounds. Equal limits fix
a coefficient. Keep these distinct from document parameters.

```python
law = dict(version="graph.v1", u=[0, 40], v=[0, 30],
           height="10+A*u*(40-u)*v*(30-v)*0.000011111111111111112",
           parameters=[dict(name="A", value=3, bounds=[0, 5])])
d.cmd.surface.law_patch(law=law, name="PatchLid", body_name="Lid")
saved = d.call("timeline.inspect", feature="PatchLid")["definition"]["law"]
saved["parameters"][0]["value"] = 1
d.cmd.timeline.redefine(feature="PatchLid", command="surface.law_patch",
                        params=dict(law=saved, name="PatchLid", body_name="Lid"))
```

The coefficient on the product is 1/90,000 rounded to a decimal.
This is the same lid as above in physical coordinates. Use only
polynomials of degree at most three in each variable. Compile and
validate the whole box again on rebuild. Generate one tensor cubic
Hermite net, then use the existing kernel sheet builder. In exact
arithmetic the polynomial lies in that space. Floating point evaluation
and construction still round. No fit tolerance is exposed for this
version. Keep the expression and placement in the design and regenerate
the net each time. Exchange files carry the resulting geometry.

### P4b — independent user equations

Use three coordinate expressions and explicit finite u and v ranges.
Validate every intermediate over the full allowed coefficient box.
Fit at the current values and repeat the fit checks on each edit.
Keep `graph.v1` compatible. The independent XYZ workflow uses the same
`surface.law_patch` command in [Python](examples/compiled-laws/runtime_surface.py)
and the UI. The saved feature owns the exact source, coefficient limits
and tolerance. The script also writes a reusable `Surface.json` and
`Fit.json` report. The [standalone evaluator](solidcore/crates/cad-geom/examples/runtime_law.rs)
can exercise the mathematical implementation separately.

```python
law = dict(version="xyz.v1", u=[0, 1], v=[0, 1], tolerance_mm=0.005,
           coordinates=["40*u+1.5*sin(6*v)", "30*v+2*ln(1+u)",
                        "10+A*exp(-u)*cos(6*v)*sin(6*u)"],
           parameters=[dict(name="A", value=3, bounds=[0, 5])])
result = d.cmd.surface.law_patch(law=law, name="UserSurface", body_name="Sheet")
print(result["spans"], result["position_bound_mm"])
```

1. Reuse the Hermite spline builder with open boundaries. Try equal span
   counts of 1, 2, 4, 8, 16 and 32 along both axes. Keep double interior
   knots for C¹ continuity. Never identify a parameter of 2π with zero
   without a periodicity contract.
2. On each span enclose both first derivatives of each source coordinate
   and the corresponding derivative hulls of the actual stored spline.
   In normalized coordinates require a fixed signed coordinate for which
   the u derivative strictly exceeds the absolute v derivative throughout.
   Require another with the roles reversed. Along any line between two
   distinct parameters, the larger parameter change forces a strictly
   monotone coordinate. This proves injectivity and regularity for both
   surfaces. It can reject a valid surface whose projection changes.
3. Extract the actual Bézier cells by inserting knots using interval
   arithmetic. Compute an upper bound on the pointwise distance from
   the equation using interval residuals at 16 nodes and fourth partial
   remainders on the entire cell. Reject unresolved cells at the work
   limit. Record the maximum accepted bound and span count in `Fit.json`.
   This bound concerns the net before any kernel edits or exchange.
4. Check the returned sheet for one face and four boundary edges after
   saving and reopening. Test rapid oscillation, invalid logarithms,
   a fold, orientation reversal and a nonperiodic endpoint at 2π.

### Enclosures from a bounded graph

Use the [enclosure example](examples/compiled-laws/runtime_enclosure.py)
to try a new law in a fresh Python session with
`enclose(doc, "cylinder", law)` or `enclose(doc, "box", law)`. It returns
the editable roof feature ID. The same construction uses four ordinary
timeline operations. Start with a box or cylinder, make a Law Patch
larger than the footprint, use Split Body with the entire patch as the
tool, then remove the upper piece and the separate tool sheet. Editing
the patch drives both the roof and its intersection with the walls.

For the demonstration, the blank is 18 mm tall with its base on z = 0.
Use a 16 mm square or a radius 10 mm disk at the origin. Both graph
coordinates run from −12 to 12 mm. The lower piece keeps the original
name by following a point at (0, 0, 1). Both examples keep the graph
strictly above that point and below the blank's top over the footprint
for the entire amplitude range of 0 to 5 mm.

| Case | Height in mm | Volume in mm³ |
|---|---|---|
| Box | 10 + A(1 − r²/100) | 256(10 + A(1 − 128/300)) |
| Dome | 10 + A(1 − r²/100) | 100π(10 + A/2) |
| Wave | 10 + A(1/2 − r²/200 + u(u² − 3v²)/1000) | 100π(10 + A/4) |

Here r² = u² + v². On the circular boundary the wave becomes
10 + A cos(3θ). The cubic integrates to zero over the disk. This tests a
curved trim whose height varies around a single cylindrical wall.

For a pond ripple use the XYZ command with x = u, y = v, s = (u² + v²)/100
and z = 6 + A exp(−0.7s − 10s⁴) cos(k ln(1 + 6s)) in mm. Choose
k = 5.5π / ln 7 so the last wave meets the nominal 6 mm rim at
radius 10 mm. The sheet extends to ±10.25 mm on both axes. Set
A = 1.2 mm initially and allow 0 through 1.5 mm. Compare the
trimmed volume with 100π times the integral of z over 0 ≤ s ≤ 1.
The spline approximates the roof. Check its fit and the volume
independently.

For the denser ripple keep the same per-face fit budget. Split the
parameter rectangle into 4 × 4 equal tiles, use the same global equation
and check that adjoining fits use matching knot subdivisions. Stitch
the roof and trim a 44 × 40 mm block. Check both crests and troughs at
360 directions each on the exported top.

For membrane mode (3,3) use a 10 mm radius, 7 mm reference height and
z = 7 + A J₃(αr/10) cos(3θ), with α the third positive zero of J₃.
Approximate the radial function using the existing language. Check
the radial approximation, spline fit, body and exported heights
separately. Opposite displacements cancel in the disk integral, so
also check the change in surface area under amplitude edits.

For the box variant, retain the circular domain and the same editable
equation. Cut a 20 mm through opening in a 22 × 22 × 6.9 mm blank
and join the surrounding frame to the cylinder. The expected volume
in mm³ is 700π + 6.9(484 − 100π). Verify the flat margin separately
from the 18 sampled lobes and write the result to a fresh directory.

The Python example assumes a new document and uses separate timeline
steps. For a future single native enclosure command, require a bounded
height check over the actual footprint, unambiguous lower piece selection,
and atomic rollback of every step on failure. Test a sheet too small
for the blank, tangency at the base or top, and several disjoint cuts.

Extend the first XYZ smoke test of the existing Thicken operation
on an open XYZ sheet. Begin with a plane and a cylindrical strip with
known offset volumes. Check both directions and symmetric thickening.
Require valid side walls and explicit failure where the offset becomes
singular or self-intersects.

### Two special cases with singularities

Keep the single-chart validity checks in place. A regular sheet has a
well-defined normal everywhere. At a double line, the user must decide
which volumes are material. Test two specific choices outside the generic
Law Patch command. Generate geometry in SolidCore and assemble it using
the same sheet, stitch, patch and Boolean commands available to users.

1. For the figure-eight Klein bottle, merge the two crossing walls in
   each radial plane. Sweep the outside and subtract the continuous
   passage. Make a quarter cut to expose the junction and both openings.
2. For the given half-domain Roman surface, trim the axial singularities
   and join the two lobes. Keep the analytic surface on the retained
   regions. Use a separate check against the original bounded expressions.

For both solids, compare with an integral of the sections, check the
kernel verdict and topology, reopen and reimport, and verify STL edge
pairing, vertex links, shell count, Euler characteristic and signed volume.
Keep source equations and construction settings beside these examples.
The designs contain control nets and downstream features. Editing the
equations in the timeline still requires a future multi-chart feature.

## Surface geometry acceptance

For a torus with major radius R, require a proven positive margin on
`0 < rho(u,v) < R` over the whole domain. This keeps each normal-disc ray
at one positive radius and the surface clear of the rotation axis. Check
the winding form structurally, including after parameter edits. Preserve
the existing dimension and frequency limits. Track a conservative total
frequency per axis because products of waves can exceed the limit even
when each factor is admissible. Composing exp or ln with a periodic wave
can produce infinitely many harmonics. Initially keep those expressions
out of the frequency-limited torus fitter. Admit them in a later change
only with a direct error proof, using a narrow periodic bump such as
`10 + A*exp(-k*(1-cos(3*u-v)))` to test missed features. Check the fitted surface
separately because interpolation can introduce overshoot or folds.

Begin with a fixed grid. Return an explicit refusal when proof fails.
Adaptive fitting can follow measured failures. The proof must cover the
actual stored controls, including any boundary adjustment during sewing.
Check outward orientation, one-to-one coverage, paired edges, one closed
shell and the expected genus independently. Record the largest proved
position error and the largest sampled deviation separately.

Retain the [existing acceptance targets](SolidCraft_Compiled_Law_Surfaces_Work_Programme.md#stage-3--construct-fitted-patches-and-prove-the-error).
Require a per-patch position bound of 0.005 mm, example join normal
mismatch at most 0.1° and CAD volume within 0.1% of the independent
reference. For the two-wave example, averaging the square of the radius
over both angles gives `100 + (A² + B²)/2` because the harmonics are
distinct. The exact volume is `2π² R [100 + (A² + B²)/2]`. Use that
answer before comparing with any numerical fit.

## Test design

- **Every change** — Keep table-driven unit tests beside the module.
  Use `u*u - v*v` at (2, 3) to check the tuple
  `(value, u, v, uu, uv, vv) = (-5, 4, -6, 2, 0, -2)`.
  For T1 at (0, 0) expect `(13, 0, 0, -147, -42, -12)` for the radius.
  Add off-axis points so a sign error cannot hide behind zero derivatives.
  Use absolute floors near zero and scale-aware relative limits elsewhere.
- **Each evaluator change** — Generate at least 128 admissible parameter
  sets per host with a recorded seed. Compare with an independent analytic
  reference and the compiled path. Exercise interval boxes, extreme phase,
  cancellation, long chains and invalid bytes at the decoding boundary.
  Sampling checks the implementation. It cannot prove an enclosure.
- **Each fitting change** — Run the existing release law suite, log control
  counts, worst span, proof boxes and refusals. Compare warmed repeated
  evaluation, fit and verification against the compiled T1 path. Track
  allocations, node visits and peak scratch space before optimising.
- **Before application release** — Run the affected kernel, document and
  command suites, schema and layer checks, wasm build, fresh CLI and Python
  workflows, exchange and mesh checks, then repository CI before any push.
  Keep logs and models outside the checkout. Never weaken a failing test.

From the repository root with the pinned toolchain and an external
`CARGO_TARGET_DIR`, run the baseline checks with

```powershell
py -B examples/compiled-laws/reference.py
cargo +1.100.1 test --manifest-path solidcore/Cargo.toml --locked --release -p cad-geom --test law -- --nocapture
```

For R1 onwards, also run the focused tests with
`cargo +1.100.1 test --manifest-path solidcore/Cargo.toml --locked -p cad-geom --lib law::`.
Verify that the intended new tests actually ran.

See the [implementation tracker](SolidCraft_Runtime_Laws_Implementation_Tracker.md)
for results and the next change.
