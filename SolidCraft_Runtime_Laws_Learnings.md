# Runtime laws learnings

[Goal](SolidCraft_Runtime_Laws_Goal.md) · [Plan](SolidCraft_Runtime_Laws_Plan.md) · [Implementation tracker](SolidCraft_Runtime_Laws_Implementation_Tracker.md)

## Fitting editable sketch curves

- The planar sketch interpolates on chord lengths. The 3D wire uses
  centripetal Catmull–Rom. Checking an independently constructed
  Hermite spline would say nothing about the actual saved curve.
- Each fitted cubic corresponds to a uniform t interval even when
  successive spline knot lengths differ. On that interval evaluate
  the residual at 0, ¼, ¾ and 1. Its fourth derivative is the fourth
  derivative of the equation because the Bezier piece is cubic.
  The existing Law Patch interpolation estimate in one dimension gives
  a component bound of twice the largest absolute nodal residual plus
  1/64 of the fourth Taylor coefficient magnitude in local coordinates.
  Use outward interval arithmetic and combine the three bounds in
  Euclidean distance. This also counts any closure adjustment.
- A law can be valid for point sampling at `sqrt(0)` and have no
  differentiable fit there. Use `x = t*t` and `y = t` for a square-root
  nose. The native NACA example uses this substitution on both branches.
- Keep the law form and standard sketch form in separate draft fields.
  Otherwise switching forms can reinterpret degrees as radians.
- The parameter browser and the rename command walk different lists of
  sketch expressions. The first regression run caught a design parameter
  rename rewriting a local `R` in `R*cos(t)`. Exclude law curves from
  `Sketch::equation_exprs_mut` as well as the two equation list methods.
  Test the collision by reopening the design and measuring the extrusion.
- The sharp NACA 0012 trailing edge leaves a 16.21° corner. Requiring
  25° minimum triangles on that cap produces an STL export warning.
  Compact planar caps and fine chord-based curved faces preserved the
  edge and passed the independent mesh checks without changing the solid.

## Starting observations

- [Jet](solidcore/crates/cad-geom/src/law.rs) stores actual second partials.
  The [fit checker](solidcore/crates/cad-geom/tests/law/proof.rs) uses
  fourth-order Taylor coefficients divided by factorials. Mixing these
  conventions gives incorrect second and higher derivatives.
- Bare trig arguments in legacy sketch expressions are degrees. Runtime
  laws use radians. Preserve the language version at the document boundary.
- [Fitting a compiled chart](solidcore/crates/cad-geom/src/law/fit.rs)
  currently wraps a coordinate equal to 2π back to zero. That shortcut
  relies on periodicity. An arbitrary patch ending at 2π needs its actual
  endpoint. Likewise, a free sheet boundary has only one incident face.
  The existing closed-shell check cannot be reused unchanged for sheets.
- Domain restrictions must hold between sample points and over all
  allowed parameter edits. A bound on a coordinate alone cannot establish
  the sign of an expression involving several coordinates.

## R1

Each node records the original byte offset. The names resolve once at
parse time. Evaluating the same formula after an edit updates only its
coefficient. A fixed array holds 128 intermediates, reused across output
coordinates. The evaluator checks every intermediate, including a bad
logarithm multiplied by zero. Tests exercise independent byte, token,
depth, instruction and parameter limits.

## R2 and R2a

- [The range checker](solidcore/crates/cad-geom/src/law/runtime/bounds.rs)
  covers the full coordinate and coefficient box. A point can demonstrate
  failure. Only an interval enclosure can establish success. When an
  expression such as `ln(t-t+0.6)` looks unsafe because interval arithmetic
  loses the correlation between the two occurrences of t, splitting the
  interval can recover a proof. An inconclusive result carries its last box.
- The checker limits itself to 511 boxes and 24 levels. Splitting the
  widest dimension is simple, but unrelated wide parameters may use up
  that budget. Track dependencies of the failing node if this becomes
  a practical limitation. Do not loosen the domain check.
- Logarithm uses exact binary decomposition and a bounded series for
  the mantissa. Exponential uses a Taylor remainder on a reduced range
  followed by interval squaring. The fourth-order tests exercise both
  functions and composition. The existing interval arithmetic has an
  absolute widening floor. Near underflow a valid law can remain
  unresolved. The point and derivative paths still check numeric errors.
- Generic patch evaluation now requires `runtime::Value`, an extension
  of `Scalar`. External scalar implementations need finite, ln and exp
  operations. The fit test's interval Taylor series is one such example.

## Square roots

The parser and coefficient validator share one function table. A bare
`sqrt` cannot be a coefficient name. The point evaluator accepts
`sqrt(0)`. The derivative of the square root is singular there. Law Patch
checks for a strictly positive argument over the closed domain and every
permitted coefficient value, even when an outer operation would cancel
the singularity. For example, use `u` on a nonnegative interval in place
of `sqrt(u*u)`. Keep the polynomial nose parameterization for a regular
aerofoil tangent.

Check the sign before using the interval square root. That primitive
encloses only the nonnegative part of an interval. An interval extending
below zero needs subdivision or refusal. For x > 0 the first two
derivatives are 1/(2√x) and −1/(4x√x). The cubic fit check uses Taylor
coefficients through order four. At x = 1 these are 1, 1/2, −1/8,
1/16 and −5/128.

## Curves and patch faces

- A parameter value of 2π is an ordinary coordinate on an open sheet.
  The old seam rule belongs only to compiled periodic charts. A reversed
  chart can still be a perfectly regular face.
- An error estimate at grid nodes alone can miss every peak of a ripple.
  The interval Taylor calculation now supplies first and fourth derivative
  bounds to the production fitter. An independent test extracts the actual
  stored knots and bounds a residual interpolant in the Bernstein basis.
- An enclosure is one downstream use of a graph. It does not generalize
  to all parametric sheets. Keep the open sheet as a first-class output.
- The existing `surface.thicken` command accepts the fitted XYZ sheet.
  A separate solid body leaves the source sheet present. Hide that sheet
  to see just the thickened part. The one successful offset establishes
  feasibility for that thickness on this example.
- A useful counterexample to the height graph assumption is a vertical
  strip with radius 15 + cos(6v). At a fixed u, v and π/3 − v can
  give identical x and y at different heights. The y and z coordinates
  still provide a one-to-one projection on the tested domain.

- Setting the chord station to t² makes the NACA nose derivative finite.
  The area test integrates the equation independently of the sketch.
  The application demo passes 241 sampled stations to the existing
  aerofoil importer. Agreement of volumes is useful evidence but does
  not certify a distance bound along that fitted sketch spline.
- A direct graph whose coordinates have degree at most three in each
  variable is a good first sheet. The [example](solidcore/crates/cad-geom/examples/runtime_law.rs)
  checks that restriction before generating controls. Higher degrees or
  trig functions are refused on this path even when a special case could
  simplify. Degree alone says nothing about self-intersections.
- The Python commands `surface.from_net` and `surface.stitch` suffice
  to exercise a free sheet and a sewn solid. Use the kernel counts in
  `inspect.measure` for open sheets. The displayed summary counts and
  the kernel's edge and vertex counts can differ.
- The first prototype needed the accompanying source definitions and
  evaluator for edits. A saved Law Patch can instead supply the original
  inputs through `timeline.inspect`. Keep the equation in local coordinates
  and move the generated control points with the component frame.
- Hermite reconstruction has a useful limited guarantee. Every polynomial
  of degree at most three separately in u and v belongs to the span of a
  single bicubic patch. Four corner positions alone are insufficient.
  Each corner also supplies both first derivatives and the mixed partial.
  Retain independent volume and boundary checks after sewing.
- A centred 10 mm square is a useful cut through the lid. Over the square
  the two parabolic factors average 47/48 and 26/27 respectively. A cut
  down to z = 8 removes `100*(2+A*(47/48)*(26/27))` mm³. Using the peak
  height instead would overestimate the removed volume. Make the cutter
  tall enough to clear the entire allowed range, including A = 5.
- Rebuild the repository checker when updating the checkout. An older
  binary reported a missing registration for a new crate even though
  the current source already had it. The current checker passed.
- The MIT-licensed Curve Generator README describes using a surface as
  a cutting tool. The enclosure example uses that idea with the new
  graph feature. It uses no plugin code, slice sketches or plugin runtime.
  A graph extending beyond the footprint lets the kernel form the top
  trim and preserves the analytic box walls or cylinder.
- For `solid.split_body`, pass `tool_sheet="body"` and
  `tool_body_features=[patch_id]`. A list of body names alone was
  refused. `keep_name_at` keeps the base even when the upper piece is
  larger. Removing the separate tool body later in the timeline leaves
  its source feature editable.

## Circular ripple

Using squared radius avoids a square root and gives zero radial slope
at the centre. The logarithmic phase spreads the rings more evenly
than a phase linear in squared radius. The exponential envelope damps
the outer waves. The minimum logarithm argument is 1 throughout the
square. The graph is bounded between 4.5 and 7.5 mm throughout the
coefficient range, well clear of the stock ends. Its projected x and y
are the identity, so an open chart can be fitted and trimmed by a
cylindrical wall without a polar seam.

The first envelope exp(−1.3s), with s the normalized squared radius,
left a steep slope at the rim. IGES reimport reported a 0.00002302 mm
gap covered by the edge tolerance. Adding a fourth-power term in the
exponent and reducing the linear damping preserved the centre waves
and gave a flatter rim. The unchanged IGES and STEP audits then passed.

## Denser waves and membrane modes

The ripple block uses a shared global phase and independent bounds
on each tile. The 32 × 32 span limit applies to each face. Check the
fit count before stitching. The native design has 16 separate amplitude
values, so regenerate the group together to change the wave height.
The short half-width of 20 mm spans 23 half-cycles from the centre.
This gives eleven complete crest circles and a final trough at the
shorter boundary. Corner arcs and the centre do not count as rings.

For (3,3), use the first three positive zeros of J₃ to factor its radial
nodes out explicitly. With s = (r/10)², the remaining multiplier after
removing the leading cubic and these zeros is positive. Interpolate its
logarithm at six Chebyshev nodes. The expression uses exp of a degree-five
polynomial in s. The identity r³ cos(3θ) = u(u² − 3v²) keeps it smooth at
the centre. A direct series for J₃ supplies the radial reference.
This is a mode shape, with no physical frequency or transient simulation.
Colour maps are generated from exported STL heights only for verification.
Orange denotes a rise above the reference plane and blue a depression.

The square version preserves the 10 mm radial limit. Extending the
fitted expression beyond its third radial zero produces extra lobes
in the corners. A separate frame avoids this extrapolation. Its top
is 0.1 mm below the nominal 7 mm circular edge, which leaves more
clearance than the 0.05 mm position tolerance.

## Singular surfaces

The ordinary XYZ command requires a regular, injective chart. A
self-intersecting source does not define which side of a crossing to
fill. These examples specify that choice in the generating section.
Their equations are in `Source.json` beside the designs. Regenerate the
control nets to change the source. The downstream SolidCraft features
remain editable.

### Figure-eight Klein bottle

At azimuth u, rotate (sin v, sin 2v) by u/2 in the radial plane and
translate by r. The two branches at v = 0 and π meet on a circle.
After one revolution the section has made a half turn and the lobes
exchange places. A continuous choice of normal over the entire source
is impossible.

The [generator](solidcore/crates/cad-geom/examples/klein_wall.rs)
uses the runtime derivatives at u = 0 to offset the section by ±0.08 mm.
On the upper right quarter, trim the outer offset at the vertical axis
and the inner offset at the horizontal axis. Reflect the trimmed cubics
to complete the boundary. This fills the crossing. Sectional thickness
can differ from normal distance on the swept surface. The offset fit
uses 24 cubic spans per quarter and has no certified distance bound.

The fitted sections are monotone in their first coordinate within
each quadrant. Convex hull subdivision separates the inner and outer
curves. Positive radius gives each point a unique azimuth modulo the
seam. The half-angle rational arc and its double angle give a degree-six
sweep. The inner lobes make one connected passage. Opposite lobes
cancel the first moment, so the volume is 2πr times section area.
Three-point Gaussian quadrature integrates y dx exactly for the cubics,
up to rounding. A second shell in the STL is expected for the cavity.

### Roman surface

Write a = sin u sin v, b = cos u sin v and c = cos v. Then
(x, y, z) = (ac, ab, bc) and a² + b² + c² = 1. The supplied bounds
give a, c ≥ 0. The signs of b select two lobes. In the yz plane set
p = (y + z)/√2 and q = (y − z)/√2. The [generator](solidcore/crates/cad-geom/examples/roman_solid.rs)
uses the following equivalent parametrization, reflecting the second
lobe so that corresponding bridge points have equal q.

```text
x = cos(2φ) (1 + cos θ) / 4
p = ±cos φ sin θ / 2
q =  sin φ sin θ / 2
−0.73 ≤ φ ≤ 0.73,   0.16 ≤ θ ≤ π − 0.16
```

Each meridian is an ellipse. At fixed radius ρ in the pq plane, its two
branches enclose an x interval of length cos(2φ) √(1 − 4ρ²) / 2.
Inside ρ = sin(0.16)/2 the bridge joins matching ends by straight
lines parallel to p. Four planar patches cap the constant-φ cuts. The
volume check integrates the x interval over both sectors and the
bridge. The independent surface test recovers a = √(xy/z), b = y/a
and c = x/a, then evaluates the original law at atan2(a,b), acos(c).
The rational nets reproduce the retained curved faces exactly in real
arithmetic. The caps and bridge are added material boundaries.
