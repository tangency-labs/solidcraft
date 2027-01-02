## A4: certify inversion and domain ownership before enabling ellipse events

Boundary events from A3 are necessary split locations, not evidence that an
ellipse point belongs to either trimmed surface. For a proposed interior gap
point q and ellipse tangent t, seek an isolated root in the four parameters of

```text
F(u₀,v₀,u₁,v₁) = ( P₀(u₀,v₀) − P₁(u₁,v₁),
                    t · (P₀(u₀,v₀) − q) ).
```

At a numerical seed x₀, choose a floating preconditioner C and an outward
enclosure J of every Jacobian on a convex box X. Define the interval image

```text
K(X) = x₀ − C F(x₀) + (I − CJ)(X − x₀).
```

Check the actual box against the original knot domains and reject when its
coverage or derivative enclosure cannot be proved. Write r for the box radii
and M for an outward componentwise bound on |I−CJ|. If Mr < r/2 and
|C F(x₀)| + Mr < r componentwise, the map x ↦ x−CF(x) maps X strictly
into itself and is a contraction in the radius-weighted infinity norm.
The contraction implies the preconditioner is nonsingular; its fixed point
is an actual F=0. Across knot rectangles the bound applies by splitting a
line segment into smooth pieces and integrating there; this requires exact
continuity and complete coverage, not smoothness at the knot itself.
Do not integrate across a periodic identification with a nonzero
homogeneous seam jump. If legacy closure hides a positive slit (the unit
square-tube fixture leaves a gap of 2⁻⁴⁵), decline certified ellipse clipping
rather than delete its two seam carriers. A rounded pole origin cannot justify
an axial carrier; retain the finite edge when exact incidence is unproved. Preserve positive-weight Bézier preprocessing
enclosures (A2) in this test.

A separate branch-ownership check bounds the whole image P₀(X) near q;
a solution on an unrelated branch is not a witness for the selected gap.
The projected two-coordinate inverse alone is only a conditional parameter
bound. A separate certified exclusion is needed to claim a gap is outside.
A failed certificate is unresolved, not a proof of exclusion or tolerance
contact.

Fixture: P(u,v)=(u²,v,(u+δ)²), 0≤u,v≤1, δ=2⁻²⁰, cannot use the
extrapolation at −δ to assign a point to the in-domain branch at +δ;
the folded projection loses the required uniqueness. For an independent
incidence sanity check, P(u,v)=(u,v,8192(u−1/2)²) cannot meet the plane
z=−2⁻¹², even though an overwide normal enclosure can contain zero.

Sources and role: [Krawczyk (1969)](https://doi.org/10.1007/BF02234767)
for Newton preconditioning and interval error bounds;
[Clarke (1976)](https://doi.org/10.2140/pjm.1976.64.97) for local
inverse theory with generalized Jacobians. The implementation here uses a
finite piecewise-smooth segment bound rather than assuming a differentiable
map across B-spline knot lines.

## Activation boundary

The isolated inverse and slice tools do not activate ellipse clipping in
this stage. Exact intersection at one chosen slice is only an incidence
witness at that slice. It does not transfer a fitted or rounded reference
ellipse's boundary-event partition to the actual curve. The stage-3
`nominal_ellipse_events_do_not_certify_a_nearby_ellipse` fixture
makes this distinction concrete: a radius-1 carrier has no intersections
with the trim plane, whereas a true radius-(1+2⁻⁴⁰) intersection curve has
two events in a gap missed by 4096 probes. Until certified continuation
or complete boundary intersection on the authoritative inputs provides
that coverage, the new event partition must not control production
topology. Existing callers are not declared newly certified by this PR.
