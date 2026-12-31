# Runtime laws learnings

[Goal](SolidCraft_Runtime_Laws_Goal.md) · [Plan](SolidCraft_Runtime_Laws_Plan.md) · [Implementation tracker](SolidCraft_Runtime_Laws_Implementation_Tracker.md)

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

## Curves and patch faces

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
- Procedural edits through this prototype need the accompanying source
  definitions and evaluator. A native document feature must own those
  definitions and bindings to support editing inside the UI.
