# Enclosing the authoritative B-spline net

This stage transports preprocessing error, rather than asserting that a rounded
Bézier net is algebraically identical to the input B-spline.

For a tensor product with strictly positive homogeneous weight W, let
H = (X,Y,Z,W). Each authoritative control point is widened to an interval
covering exact (w x,w y,w z,w). A Boehm insertion step replaces a control
coefficient by (1−α) Hᵢ₋₁ + α Hᵢ, where
α=(k−kᵢ)/(kᵢ₊ₚ−kᵢ). Enclose the coefficient and both products outward
on each axis. By induction the resulting Bézier coefficient boxes contain
the exact extraction. The same rule applies to de Casteljau restriction.
Evaluate H and its derivative nets separately; then bound
∂(X/W) = (W ∂X − X ∂W)/W² only after proving the denominator positive.
For extrapolation, α is not necessarily in [0,1], so use interval arithmetic,
not the convex-hull property.

Zero-width extraction bounds identify a lossless net. A nonzero error
allows enclosure reasoning, not a claim of exact equality. Nonpositive
denominator bounds refuse numerical certification. This stage does not
certify existence of an intersection or change the clipping contract.

The composition here is Boehm's knot insertion with outward interval
arithmetic on homogeneous controls; the Bézier operations use the same
Bernstein recurrence as Farouki and Rajan, not a fitted comparison:
- [Boehm, Inserting new knots into B-spline curves (1980)](https://doi.org/10.1016/0010-4485(80)90154-2).
- [Farouki and Rajan, Algorithms for polynomials in Bernstein form (1988)](https://doi.org/10.1016/0167-8396(88)90016-7).

Regression: homogenization can round two distinct positions to the same
stored numerator: w=3/2, y_A=3/2+2·2⁻⁵² and y_B=3/2+3·2⁻⁵².
An equality proof must not use those rounded numerators alone. The
coefficient interval preserves the discrepancy as uncertainty. Local
regressions also cover derivatives lost by dehomogenizing before differencing
and subnormal de Casteljau terms.

## Avoid the doomed first subdivision pass

For just one finite bicubic Bézier span with nominal unit weights on each
body, after existing discovery finds no implicit field or other result, the short
nonlocal subdivision has two early refusal exits: budget and resolution.
It defers all leaf traces until the subdivision stack is empty. A single
reachable unresolved resolution stop proves that subdivision cannot return
a result: depth-first traversal either reaches it or refuses earlier.

The probe follows the same authoritative subdivisions and predicates. A
bounded numerical search ranks children only; neither its residual nor its
failure proves incidence or allows a new geometric result. If it finds a
witness, enter the same ordered algebraic fit retry as an ordinary refusal.
If no form is found, replay the original pass to recover its exact point and
budget diagnostic. A miss, unsupported pair, or existing discovery result
takes the original route. This does not activate the new clipping path.
