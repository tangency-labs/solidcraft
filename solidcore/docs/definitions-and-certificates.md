<!-- SPDX-License-Identifier: Apache-2.0 -->

# Definitions and certificates

This page is the foundation every exact construction in the kernel rests on: what a surface is,
how its B-spline is made from that, and what proves the two agree. It is written for a reader who
knows NURBS and interval arithmetic and is stuck on a case: it gives the theory, the invariants a
reviewer checks, and where each piece lives in the code. Numbers in brackets are references (end of
page). Every name below is a name in `crates/solidcore/src` on main; a path without a crate is
relative to it.

Contents:
1. [Purpose and the one rule](#1-purpose-and-the-one-rule)
2. [Scope](#2-scope)
3. [From S to B](#3-from-s-to-b)
4. [The certificate](#4-the-certificate)
5. [Exactness classes](#5-exactness-classes)
6. [The exact extension](#6-the-exact-extension)
7. [Invariants](#7-invariants)
8. [If you're stuck](#8-if-youre-stuck)
9. [References](#9-references)

---

## 1. Purpose and the one rule

**A surface is its definition S.** S is what the surface is, mathematically: a rolling-ball round
between two supports, a profile carried by a screw motion, a patch of a corner ball's sphere, a
face continued past its side by its own polynomial. S is evaluated on demand from a small set of
data, never eliminated into a single closed form [5].

**Its B-spline B is a certified approximation of S, never the truth.** B (the net) serves
bounding boxes, the surface cache, tessellation, display and a solver's first guess. It is stored
beside S with a bound ε, and ε is proved: every point of B lies within ε of S at the same
parameters. Where B is S exactly (a plane, a quadric's rational form, an exact round), ε is 0 and
the proof is an identity checked on control points.

The other rules follow from that one:
- a check that samples points is not a certificate [3]; a bound is enclosed, never estimated;
- a construction that cannot be proved within its bound is refused, naming the size that would
  build; a tolerance is never widened to let it pass;
- final answers (intersection points, projections, the model check, continuity grading) are
  solved on S; B is never an operand whose error stacks under later operations [4, 6];
- "exact to rounding" is enough: bounds are gated at part scale, and nothing chases below about
  1e-10 at tens of millimetres (§5).

## 2. Scope

This page covers what is shared: the definition contract, the S → B construction for each kind,
the certificate and its enclosures, rounding bounds, the exactness classes, and the exact
extension of surfaces.

| topic | where |
|---|---|
| the rolling-ball blend: spine, rails, sections, corners, refusals | [generic-blend.md](generic-blend.md) |
| swept walls (screw and path motions) in depth | [procedural-sweep.md](procedural-sweep.md) |
| surface/surface intersection, and how it reads S | [ssi.md](ssi.md) |
| which layer owns which job | [layers.md](layers.md) |

Here the blend and the sweep appear only as definitions with a net and a bound; how their
geometry is built is in their own pages.

## 3. From S to B

![S and its certified net B inside the ε band.](definitions-and-certificates/s-and-net.svg)

*Figure 1. Look at the net B staying inside the pale ε band around the definition S, though it crosses S and its control points lie far off it.*

### 3.1 The kinds

Every face whose surface has a definition reaches it through one accessor:
`Surface::procedural_blend()` (`surface/surface/p2.rs`), which returns a `BlendRef`, and
`Surface::procedural_sweep()`, which returns a `SweepRef`. A definition that rides on a surface of
another kind is a `KeptDefinition` (`surface/procedural_blend.rs`). The check that a blend made
only definitions is `blend::definition_check::is_definition`, which is
`procedural_blend().is_some()`.

| kind | S | B | ε | code |
|---|---|---|---|---|
| analytic surface or curve | plane, cylinder, cone, sphere, torus, circle, line | its rational form on quarter arcs | 0 | `eval::form`, `surface::implicit` |
| exact round | a round of an exact class (§3.3) | that class's analytic or rational surface | 0 | `surface::procedural_blend::exact::ExactRound` |
| procedural blend | two supports, sides, radius or law, order, thumbweight, leader, seeds | Hermite rows along s, exact section across | certified | `surface::procedural_blend::ProceduralBlend` |
| corner face | Ball, Swept, End, Setback or Mixed, each by its construction | the construction's patch | 0, or the rule's | `surface::procedural_blend::corner::CornerDefinition` |
| swept wall | a profile carried by a screw or path motion | the sweep's rational B-spline wall | certified | `surface::procedural_sweep::ProceduralSweep` |
| drafted face | a face turned by its draft angle about its hinge | the drafted plane or cone | as stated | `offset::draft::DraftDefinition` |
| extension | a surface continued past its side (§6) | the source's net, kept, plus the extension | 0 over the source, a bound past it | `surface::extend` |

`BlendRef` has four variants, `Procedural`, `Exact`, `Corner` and `Draft`; `KeptDefinition` has
`Round`, `Corner`, `Sweep` and `Draft`. A corner face, an exact round or a drafted face keeps its
own surface kind (a torus stays a torus, so every match on the kind still sees it) and carries its
definition beside it.

The blend definitions are always built and read.

### 3.2 Exact nets: lines, arcs and quadrics

Where S is rational, B is S. `eval::form` builds the NURBS form of every analytic kind on rational
quadratic quarter arcs laid on the frame's quarter grid [16, A7.1]: quarter q runs from qπ/2 to
(q+1)π/2, and an angle θ in it has form parameter q + u in closed form (`eval::form::param`,
`eval::form::angle`). Every form on one frame has the same parameter at the same angle, so a
circle edge and its cylinder agree along it and the pcurve is a straight line in (u, v). A
cylinder or cone is the arcs times a degree-1 line, a sphere the arcs times arcs of latitude, a
torus the arcs times the arcs of its tube.

A form kept beside its analytic label is proved to be on it, not assumed:
`surface::implicit::lies_on` composes the analytic surface's implicit equation (`Implicit`:
plane, cone, sphere, torus) with the net in homogeneous coordinates, which gives a polynomial in
Bernstein form on each Bézier patch. The patch lies on the surface exactly when every coefficient
vanishes, and each coefficient is checked against the rounding of computing it (§4.4).
`AnalyticSupport::check` refuses a form moved off its label.

### 3.3 Exact rounds

Fixed-radius rolling-ball rounds of the configurations Dahl and Krasauskas classify are rational
[2, 12]. `ExactClass` (`surface/procedural_blend/exact.rs`) names them: `Line` (the cylinder about
a straight spine), `Circle` (the section turned about a common axis), `Point` (a piece of the
ball), `Chord` (a chamfer between planes: the plane through the feet; with a sagitta, a weld bead's
arc: the circular cylinder through the feet's lines, `fillet_exact::arc_section_implicit`), `Conic`, `ConicPair` and
`NodalQuartic` (canal surfaces on those spines). `ExactClass::of_spine` maps the classifier's
`BlendSpine`; `BlendSpine::Traced` has no exact class and is built as a procedural blend.

An exact round stores bound 0 and is re-certified by an identity: the supports classified again
give the same class, and the net lies on that class's surface derived from the supports alone
(`surface::implicit::check_exact_net` with an `ExactNetCheck`). The definition is a set's, not a
parametrisation's: the net reversed, swapped, split or trimmed is still on S, so those edits
carry it.

A round of the `Circle` class is certified on its own torus. The class is read within the body's
tolerance, so supports only that close to it (a plane 1e-13 off square to a cylinder's axis, as a
record can carry them) have no torus that touches both exactly, and the round the solver builds,
tangent to the supports as they are, lies on a torus of its own. Its definition is that torus: the
torus of the net's own form (`own_torus`: a revolution's axis and generating arc, or a torus's
label), which the form is proved to lie on (`lies_on`), at bound 0; and the distance from it to the
class's torus derived from the supports, stated (`ExactRound::supports_distance`) and refused past the
tolerance the class was read within. That distance is taken where the net is, over its control
points' hull (`tori_apart_over`): an arc of radius R and length L fixes its centre only to its points'
rounding times (R / L)², so on a wall of a few hundredths of a degree the two tori's centres and radii
are 1e-5 mm and more apart while the tori are within 1e-9 of each other along the round. Where the hull
reaches round the axis, it is the axes' angle times the reach, the centres' distance and the radii's
differences. Supports exactly of the class give a distance at rounding. The supports are never moved
to fit.

### 3.4 The blend definition

`ProceduralBlend` holds the net (`net`, a `BSplineSurface`) and the definition
(`BlendDefinition`): the two supports by value, the ball's side of each, the offsets or the radius
law, the section's order (0 chord, 1 the ball's circle, 2 to 4 Gⁿ), the thumbweight, the leader,
the seeds, the bound, and the map from the net's parameters to the definition's. A support may
itself be a blend, at most `BLEND_MAX_DEPTH` (3) deep.

S is evaluated by solving one station per point (Newton from the seeds; the stop is
`station::STATION_STEP` = 1e-12 relative in each foot parameter, or a foot that moves no more than
its rounding; beside a pole, where the rounding of the net's normal keeps the steps above both, a
solve whose steps are spent goes on with a sphere's normal taken from its centre, and any other has
its feet once they move no more than `STATION_STEP` of the faster parameter does) and the section in closed form
along it; derivatives come order by order from the implicit function theorem
(`ProceduralBlend::evaluate_definition`). For a ball of one radius with no law between two supports
that are not blends and share one height profile over a plane, the station closes on the profiles' parameters instead of the heights, which keeps it regular where the
rails meet ([generic-blend.md](generic-blend.md) §2.3). B is built span by span: along s, the cubic Hermite
interpolant of the section's rows at two stations; across, the section's exact rational form.
Stations stand at the rails' and leader's knots and wherever a foot crosses a support's knot line
(`blend/fillet_section/section.rs`). Knots are inserted until each span's bound is at most a tenth
of the zone tolerance (`target = 0.1 * tol`).

### 3.5 Corner definitions

`CornerDefinition` (`surface/procedural_blend/corner.rs`) has one variant per corner kind
(`CornerKind`), each defined by its construction:

| variant | S | B, ε | re-certified by |
|---|---|---|---|
| `Ball(BallDefinition)` | the corner ball's sphere, bounded by its three sections | a `BallPatch`, 0 | `eval::sphere` on the net and every loop curve (§4.6) |
| `Swept(SweptDefinition)` | the rounds' end section revolved about the side edge | an exact torus, 0 | `lies_on`, and the torus derived from the definition being the net's |
| `End(EndDefinition)` | the support face (or its extension), bounded by the patch's loop | that face's form, 0 | `lies_on` on the support |
| `Setback(SetbackDefinition)` | the fill rule on the rounds' end jets and the faces | the rule's patch, 0 | running `blend_setback::fill_hole` again: the net must be its patch, number for number |
| `Mixed(MixedDefinition)` | the bicubically blended Coons patch of four sides and ribbons | the rule's patch, within the construction's tolerance | the rule run again on the sides |

`CornerDefinition::recertify(k, net)` dispatches to these; `CornerDefinition::transform` moves the
definition with its net.

### 3.6 Sweep definitions

`ProceduralSweep` (`surface/procedural_sweep.rs`) keeps a profile and a `Motion`. A screw motion
(`ScrewMotion`, optionally with a `RadialLaw`) turns the profile about an axis and lifts it in
closed form; the net's spans turn at most `MAX_HALF_ANGLE` (π/8 half angle, an eighth of a turn per
span). Because the motion at a fixed angle is affine in the point, B − S is the same for every
profile point, and the bound reduces to two scalar functions of the span's half angle, the lift's
error and the offset's (`lift_error_bound`, `offset_error_bound`), each enclosed in rounded
interval arithmetic (`atan` by its alternating series with its remainder), never sampled.
`ProceduralSweep::certify` returns `sqrt((λ E_l*)² + (D/2 E_o*)²)` plus `ProceduralSweep::floor`.

A path motion (`procedural_sweep::path::PathMotion`) carries the profile in the path's
rotation-minimizing frame [1, 17], in closed form on line and arc spans. Its net is fitted by the
sweep, and stands only with its certificate: |B − S| is a convex combination of the control
points' errors, each bounded over cells by a Taylor expansion with second derivatives from control
polygons. A spline or closed path has no definition yet. Details are in
[procedural-sweep.md](procedural-sweep.md).

### 3.7 Who reads S, who reads B

`NetScope` (`surface/procedural_blend.rs`) decides, per kernel, whether a definition answers an
evaluation with its net. `NetScope::new` takes any net (meshing, display, the surface cache, a
solver's first guess); `NetScope::within(k, tol)` takes a net whose bound is at most `tol`;
`NetScope::exact` asks for S. `ProceduralBlend::net_answers` is `tolerance >= bound`. Scopes nest
and the innermost decides; a definition's own station solve evaluates its supports exact, so S
stays exact to rounding inside any scope. `SweepRef` follows the same contract.

## 4. The certificate

![Interval enclosures shrinking under subdivision, and a Krawczyk box mapped into itself.](definitions-and-certificates/enclosures-and-krawczyk.svg)

*Figure 2. Look at the boxes tightening level by level until they certify, and at K(X) lying strictly inside X, which proves the one root.*

### 4.1 What a certificate proves

A certificate for a net is a number ε and a proof that |B(p) − S(p)| ≤ ε at every parameter p of
the net's domain, through the map to the definition's parameters. A bound at the same parameters
gives both directions of the Hausdorff distance: every point of B is within ε of a point of S, and
every point of S of the face is within ε of a point of B. It is a statement about the exact real
numbers of S and B, with every rounding of computing either inside it.

What it does not prove: anything about a point outside the domain (an extension is certified on
its own, §6), or about S itself being well defined beyond the stations solved (that is the station
solve's existence proof, §4.3).

### 4.2 Enclosures

An enclosure is an interval guaranteed to contain a quantity. The kernel uses three kinds:

- **Rounded interval arithmetic.** `blend::fillet_section::interval::Ivl` is a closed interval
  whose every operation is widened outward past its rounding (`round_down`, `round_up` move a
  result by twice its rounding error). An undefined result (a division by an interval holding 0, a
  NaN) is the whole line, which no test passes [9, 10, 11].
- **Bernstein bounds.** A polynomial or rational piece in Bernstein form lies in the convex hull of
  its control points when its weights are positive [18, 16]. Bounds on B, on a difference of two
  nets, and on derivatives come from control nets: for two rational Bézier patches with points
  P_i, Q_i and weights w_i, v_i, |B − H| ≤ max |P_i − Q_i| + max |Q_i − c| · max |w_i v_j − v_i w_j|
  / (min w · min v) for any point c (`blend::fillet_section::recertify::net_distance`).
- **Taylor forms.** Where plain intervals over-estimate, a function is enclosed by its Taylor
  coefficients over the box with a remainder; the blend's certificate carries the feet's series to
  order 4 in s and n in the section parameter (`blend::fillet_section::series`, `tay`), and uses the
  centred form where one order more is held (`definition_box`). The remedy for an over-estimate is a
  tighter enclosure [8, 10], never a sampled check.

Each enclosure is cut at knots: a polynomial piece is exact only on its own span, so a box across a
knot line is enclosed piece by piece and hulled (`certificate::nurbs_partials_over_box`).

### 4.3 Existence and uniqueness: Moore and Krawczyk

A definition is usually implicit: a station is the root x of F(x; s) = 0 (the feet on both
supports, given s). Enclosing S over a span needs the root over the whole span, proved to exist and
to be the only one in its box. With x̃ the box X's midpoint and Y an approximate inverse of
F′(x̃), Krawczyk's operator [7] is

K(X) = x̃ − Y F(x̃) + (I − Y F′(X)) (X − x̃).

Moore's test [9, 10]: if K(X) ⊆ X, X holds a root; if K(X) lies in the interior of X and
‖I − Y F′(X)‖ < 1, the root in X is unique and lies in K(X).

`blend::fillet_section::certificate::gn_enclose_over` runs this on the four foot parameters for
every s in the span at once: the box starts from the hull of the guesses at the span's ends, the
Jacobian is enclosed over the box, Y is the inverse of its midpoint (`inverse4`), and q is the row
norm of I − Y F′(X) rounded up; where that is not below 1, q is the same norm with each unknown
weighed by its own scale (the reciprocal of its column's largest entry in the midpoint Jacobian,
`geom::krawczyk::contraction_in`), where that is smaller. The unknowns can be on scales thousands
apart (a torus's parameter a whole turn per unit beside a plane's in millimetres), and the plain
row sums then add unlike units and stay over 1 however short the span. The theorem holds in any
norm [9, 10], and the feet's coefficients are bounded in the norm q was taken in. When K(X) is strictly inside X and q < 1 the box is proved and
intersected with K(X). When q < 1 but K(X) is not inside, the next box is sized from the
contraction (radii (I − |C|)⁻¹ d, padded by half). When q ≥ 1 the span is too long for one
preconditioner and nothing is proved. At most 8 Krawczyk steps run; there is no recursion.
`gn_enclose` is the same with the faces' polynomial pieces chosen at the span's middle.

The Ball corner's centre uses the same test in three unknowns (`blend::blend_corner::ball`, private
`ball_certified_root`): Newton from the origin on the three offset quadrics, then Krawczyk on a box
about the iterate. The quadrics' gradients are affine, so the Jacobian over the box is the
iterate's plus 2A times the box, exactly.

### 4.4 Rounding: Higham's γ_k

Every certified bound includes the rounding of computing it. The one copy is
`nurbs::math::gamma(n)`, Higham's γ_n = n u / (1 − n u) with `nurbs::math::UNIT` = u = 2⁻⁵³: the
relative error bound of a chain of n rounded operations in the standard model [14, §3]. A bound is
written as the operations it counts:

| where | count | what it bounds |
|---|---|---|
| `eval::collapse` (private `de_boor`) | γ_(12p+4) of the largest coordinate | de Boor's p levels, three operations for each coefficient and four for each convex combination |
| `eval::collapse` (private `bezier_piece`, `rational_partial_bound`) | G γ_(12p+4) of the largest coordinate, G the levels' growth (\|1 − α\| + \|α\| past a span); γ_6, γ_3 and γ_2 on lengths, weight products and weights; the bound × (1 + γ_32); the moved net's gap √3 γ_2 (\|c₀\| w + \|h\|) / w | a rational net's rows in Bézier form over a piece, blossomed past their span, and its partial bound, taken on the net moved by minus its box's middle c₀ |
| `eval::sphere` (`Coefficient::finish`) | γ_(8 + 8·degree + terms) | a Bernstein coefficient of \|H − CW\|² − R²W² |
| `blend::fillet_section::recertify::precision_floor` | G (D + γ_K M), K = 2(n + 1) + 6 | the net's rows from the stations |
| `surface::procedural_sweep::ProceduralSweep::floor` | G γ_(2(p+3)+24) (A + (R + λ)Θ + R) | the sweep's net and evaluation |
| `surface::surface::p8` (`revolved_rounding`) | γ_64 (Σ over the two surfaces of (1 + \|slope\|) · farthest corner from its own origin + \|radius\|) | a distance across an axis, a height or a radius read in the bound on how far two cones or spheres part, and the distance between two axes |
| `surface::implicit::lies_on` | γ_K, K = 4d(p + 1)(q + 1) + 16 | an implicit equation's Bernstein coefficient |
| `surface::implicit::side_bounds` | the patches' points widened by `off_surface_bound`'s γ_(8L+16) A (and γ W_max in the weights), then rounded interval arithmetic: the move to the placement's frame and every Bernstein coefficient of W^d F, each binomial weight an exact integer | \|F\| over a Bézier patch of a net of a sphere, cone or torus, the certified line solve's side test dividing it by F's other factor |
| `query::tangent_edge` (`node_error`, `lebesgue`, `piece_bound`, `acute_piece_bound`, `obtuse_bound`) | δ = (γ_4 π + 4u + γ_3(\|m\|/h + 1)) (1 + γ_4): the angle, its cosine (libm, 2 ulps) and the mapped node; Λ ×(1 + 16u); the atan/atan2/acos results ×(1 + 8u) | the Chebyshev nodes' rounding (the Markov term ΛδD²) and the tangency angle bound |
| `sweep::stations` (`rail_crossing`) | γ_5 S_i, S_i = Σ_j (\|x_ij\| + \|p_j\| w_i) \|t_j\| | a rail's Bernstein distance coefficient from a station's plane; within it, taken as 0 |
| `surface::extend::analytic` (private `certify_iso`) | γ_(12L+6) A_j, plus the plane's own (a parallel's height γ_(12L+7), a meridian's normal γ_(12L+8) + γ_12), × (1 + γ_16) | an extended analytic's iso control point off its plane, from the joint on (the source's own points before it are held by its label's check); L de Boor levels, A_j its stencil's size (#15039) |
| `surface::sphere::meridian_rounding` | S · 1.75 (γ_K + γ_33) \|P\| + 3.5 γ_4 \|P\| + γ_31 π r, K = 16(p + q + 2) | a half meridian's end angle as `IsArc` fits it; S its first-order conditioning, read off the fit (`end_angle_conditioning`) (#15039) |
| `primitive::primitive_creation::p2::taper_walls` (`touch_bound`, `circles_may_meet`) | γ_16 (\|w\| + \|q\| + r); γ_12 (D² + (r_a ∓ r_b)²) | a draft's line's foot q off its circle (\|q\| − r) and circle/circle reach at a section crossing; within it, taken as touching |
| `solidcraft-feature-shaft-spline` `bound` (`sin_cos_at`, `atan_at`, `off`, `apart`) | sine, cosine and arc tangent enclosed from their series after taking off quarter turns (against pi enclosed) or halving the angle, the remainder of each series added as an interval; a length by a square root; every operation an outward-rounded `Ivl` one. Nothing is taken from the platform's sin, cos, atan or hypot, whose precision Rust leaves unspecified | the enclosures the tooth module's certificates below are made of, and the distance of a computed point from the true one |
| `solidcraft-feature-shaft-spline` `outline::sampled` (`bound::chord_bound`) | h²/8 · max \|P″\|, or its part across the chord where P′ runs along the chord on the whole stretch, from enclosures of P′ and P″ over the stretch; plus E, the larger of the proved distances of the chord's two computed ends from the curve; the width h rounded up | a chord between two computed points of a flank, a fillet or a spline piece, off its curve (Hausdorff) |
| `solidcraft-feature-shaft-spline` `involute` (`Flank::off`, `Fillet::off`, `HubFlank::off`) | the computed point (the platform's functions) measured against the true point enclosed in `Ivl` with `bound`'s series: `bound::off`, the largest distance from the point to the box. A root fillet's box widens by about ρ/\|v_c\| where the tip round's centre nears the line of rolling, and its bound with it | E of `sampled` for the three tooth curves, each point by itself |
| `solidcore-hlr` `hlr::surface` (private `Nurbs::rounding`, `Nurbs::cells_near`) | K = 2 γ_(12(2p+1)) + γ_(12p+8), p the sum of the degrees: 2 (K (m + A w) / (w₀ − K w) + γ_2 A) + 4 γ_32 A, × (1 + γ_32), m and w the net's largest homogeneous coordinate and weight, w₀ its least weight, A its largest coordinate; then γ_64 (2 A + \|p₀\|) in the test of a ray through p₀ | how far a spline patch lies from the hull of the four corners of a cell of its sample grid, by the control points of its part there, and whether a ray passes farther than that |
| `solidcraft-feature-shaft-spline` `bspline::stretch_bend` (with `span_bend` and `outline::stretch_bends`) | 2 γ_(12p+4) of the largest active control coordinate, over the span of a break stretch's start and of its end; the Bezier points of the part of the span in hand, by blossoms in `Ivl`, and the hulls of their first and second differences, each cut to the whole span's hodograph hull | E, P′ and P″ of `sampled` for a part of a spline piece |
| `solidcraft-feature-shaft-spline` `outline::arc_steps` (with `Piece::chain`) | the sagitta 2 r sin²(δ/4) of the widest step δ = \|sweep\|/n + 2 γ_3 (\|start\| + \|sweep\|), plus an allowance E = 2 (256u r + γ_2 (\|c_x\| + \|c_y\| + 2r)) for a point; every point the chain computes is measured against the arc's true point enclosed (`bound::off`) and the arc refused where one lies farther off than E | a chord of an arc between two computed points, off the arc |
| `solidcraft-feature-shaft-spline` `outline::less_gap` (with `curve_tolerance`) | the gap as `bound::apart` bounds it (differences, squares and a square root in `Ivl`), taken off the tolerance in `Ivl`; a curve given as points, whose chords an outline cannot prove again, is proved to 63/64 of the tolerance by the tooth modules and its gap must fit in the rest | the chord that closes a piece on the next piece's start, pieces joining only within the join allowance |
| `solidcraft-feature-shaft-spline` `involute` (`Fillet::separation`) | a second-order Taylor form of the test's function over each stretch, value and slope at the middle (or an end) and the second derivative over the stretch, all in `Ivl` | a root fillet strictly inside the wedge between the middle of its tooth and the middle of the next space |
| `solidcraft-feature-shaft-spline` `fit` (private `certificate`) | `nurbs::crv_deviation::certified_distance` between the spline and the source as the spline of degree 1 through its points, each point at its own parameter of the spline (its foot; the parameters never go back, a run of equal ones spread apart); a chord the spline bends on (2 · du²/8 · max \|S″\| from `span_bend` over a quarter of the allowance) is first cut at points of the chord itself, each such point 6 γ_4 m off the chord, added to the bound; the sum rounded up | a fitted spline off the points of its source and the chords between them (Hausdorff) |
| `nurbs::b_spline_surface::closure` (`boundary_gap_bound`) | γ_2 \|x\| + `MIN_POSITIVE` on each Euclidean point whose weight is not 1 (a reciprocal and a product; none for weight 1), each length × (1 + γ_8) (a length whose largest component is below 2^−500 taken as twice that component), the spread as (ρ_max/ρ_min) × (1 + γ_6) − 1 (exactly 0 for weights equal pair by pair), the sum × (1 + γ_4); each factor leaves about 3u spare, which covers the `− 1` after the ratio and the arithmetic inside each length | the gap between a net's two boundary curves in a direction clamped with exactly degree + 1 end knots (the other direction too): max \|b_j − a_j\| + (ρ_max/ρ_min − 1) max \|a_j − a_0\|, ρ_j the lines' weight ratios; 0 for a pair of bit-equal homogeneous points; every weight of the net must be a positive normal number with a normal reciprocal and every ratio normal, and an overflow certifies nothing; `move_seam` closes a direction where it is within the face's tolerance and the boundary weights are equal (`closes_within`) |
| `surface::implicit::off_surface_bound` | γ_(8L+16) A, A = max \|H\|∞ + \|O\|∞ W_max of the source net (the net the patch was cut from), slack 2γA (1/W₀ + (1 + γ) W_max / (W₀ (W₀ − γ W_max))) | a Bézier patch's points after extraction and decomposition: L ≤ L_u + L_v knot-insertion levels, L_u = 2p + p(p − 1)/2 (the extraction's p − mul and p − mur, and the decomposition's chain through the points saved at up to p − 1 earlier knots, Σ_{i=1}^{p−1} i; derived loop by loop in the fn's docs and checked against the loops for degrees 1 to 10 by `the_rounding_count_covers_the_insertion_chains`), L_v alike in q; γ_8 a level (the ratio's two subtractions and division, its complement, `CPoint::combine2`'s two products and sum), 1 for the size's feedback, 8 more for the coefficients' scale |
| `surface::implicit::cone_radius_floor` (with `radius_at_height_ends`) | each control point's height along the unit axis widened by 64u (\|X − O\|∞ + \|O\|∞) for its own rounding and by `off_surface_bound`'s slack 2γA (1/W₀ + (1 + γ) W_max / (W₀ (W₀ − γ W_max))), γ = γ_(8L+16), × (1 + 8u); R = r + t \|a\| s at the least and largest height in rounded interval arithmetic | a cone's radius function over a net cut from a source net (linear in the height, the net in its points' hull), the least of its two ends |
| `surface::surface::assert_valid` (private `end_radius_rounding`) | e = γ_12 \|a\|: the half angle `a` as made and taken between degrees and radians, moving tan a by at most (1 + tan² a) e / (1 − \|tan a\| e); γ_4 \|tan a\|: the height `h` of the end, the tangent and their product; both × \|h\| (1 + γ_8) | the radius `r + tan(a) h` of a cone at the end that is its apex, off 0; over \|tan a\| it is the apex's height off that end. The check of a cone allows both beside `EFF_ZERO`, which one unit in the last place passes from 8 m on; nothing at h = 0 (the radius is `r` as stored), nor where the bound passes the radius's whole change along the cone or `EFF_ZERO_SQRT` (1 + r) |
| `surface::cone::Cone::moved_parameter_gap` | 4ε of the largest \|D_i\| for its norm and 64ε S, S the largest coordinate of the four Cartesian row ends (`fl(H / w)`) and the shift; about 30u S a coordinate of each D_i; 4δ of the largest \|X'_i\| where the weights differ, δ ≤ `EFF_ZERO` their largest relative difference plus ε | a cone moved along its axis against the cone at the same parameters, both NURBs with bit-for-bit equal sweep knots and degree, weights equal to `EFF_ZERO` and a linear generator (degree 1): with equal weights both are `Σ c_i(u) X_i(t)` with the same non-negative `c_i = N_i w_i / Σ N_j w_j` summing to 1, so the gap is a convex combination of the rows' differences, each affine in `t` and largest at an end; weights δ apart move each `c_i` by at most `c_i 2δ / (1 − δ)` (the proof is in the fn's docs) |
| `nurbs::crv_deviation::knot_shift_bound`, `eval::pcurve` (`boundary_gap_of`) | δ = γ₇ (max(\|t₀\|, \|t₁\|) + (t₁ − t₀)) + 4·2⁻¹⁰⁷⁴ a knot of the affine map onto an edge's interval (the underflow of the map taken as four subnormal steps); the curve's shift is the largest over t of Σ of the legs whose window holds t, each \|ΔP_i\| min(1, p δ / g_i), a leg with g_i = 0 (zero-width) counting its whole \|ΔP_i\|; each \|ΔP_i\| is `norm_up` of the coordinate differences, scaled so its squares cannot underflow and rounded up (γ₈, the subtractions included), the share and weight γ₄, so a weight is within γ₁₂ ≤ γ₁₆; the prefix sums' allowance 2 γ_(n+2) · total (total the sum of every leg's weight) and × (1 + γ₁₆), plus 4·2⁻¹⁰⁷⁴ a leg for a weight that underflows; the sum of three terms (the formed curve's `moved`, the certified distance, the shift; the extraction is a copy, 0) × (1 + γ₈) | a boundary iso-curve's control row on the edge's knots, mapped, against its exact image (the proof is in the fns' docs: the cumulative sums of the B-spline basis are the CDFs of the Curry–Schoenberg densities, which two knot vectors within δ couple within δ) |
| `nurbs::crv_deviation::onto_unit_interval` | δ = γ₄ + `MIN_POSITIVE` a knot of the affine map onto [0, 1] (the length, its reciprocal, a difference and a product; the last for a product that underflows); `knot_shift_bound` of the mapped curve, added to the bound handed in, × (1 + γ₂); nothing for a curve already on [0, 1] or without an interior knot | a fitted curve mapped onto [0, 1] against its exact image, so a bound of the fit on its own domain holds for the curve given back |
| `eval::pcurve` (`edge_form`) | 2 γ₄ S (1 + 2 max \|t\|) + 4·2⁻¹⁰⁷⁴, S the line's largest coordinate; 0 where both interval ends are 0 or 1 (the line's own ends); a B-spline edge, rational or not, is its own, 0 | a line edge formed as the degree-1 spline through its points at the interval's ends (the proof is in the fn's docs: three roundings a coordinate, the norm of three √3 of one) |
| `eval::pcurve` (`rational_gap_of`) | the largest `norm_up` of the differences of the Cartesian control points (each a quotient `fl(x / w)`) of a rational edge and a rational boundary iso-curve on bit-for-bit equal knots (the iso's mapped onto the edge's interval), degree and weights, plus 8 γ₂ S (S the largest coordinate of either set), × (1 + γ₈) | the distance of two rational curves on one knot vector and one set of positive weights `w_i`: both are `Σ R_i(t) X_i` with the same non-negative `R_i = N_i w_i / Σ N_j w_j` summing to 1, so their difference is a convex combination of the `X_i` differences (the proof is in the fn's docs); any other pair of rational curves of one degree is `eval::boundary_mobius`'s, and a rational one against a polynomial one is not bounded and goes to the kernel |
| `eval::boundary_mobius` (`piece_gap`, `Spans`; `eval::pcurve`'s `rational_along`, `pace_across`) | on each piece, `max \|P_i − Q_i\| + (M / m − 1) max \|Q_i − Q_0\|`, `P_i`, `a_i` the edge's Bézier points and weights there, `Q_i`, `b_i = β_i r^i` the boundary's, `m ≤ a_i / b_i ≤ M`; a weighted coordinate off by `c X` and a weight by `c W`, `c = 2 γ_(12 (I + 1)) + γ_(8 p² + 8)` (`I` knots inserted, `X`, `W` the curve's largest), so a point by `2 (c X / w + S η)` a coordinate, `η = c W / w`, counted as `8 (c X / w + S η) + 8 γ₂ S` on a difference and on the `Q_i − Q_0`; `M / m` × (1 + γ_(8p+16) + 8 η); `2 γ₂` of each curve's speed `2 p (w_max / w_min) max \|P_i − P_j\|` for the rounded ends of the pieces; × (1 + γ₈). To which the stored pcurve adds `ε pace + ε' across`: `ε = \|x w − h\| / w` (the numerator exact, by one fused multiply-add, plus 4·2⁻¹⁰⁷⁴) the most a stored `h / w` is off the break `x` it stands for, `pace` the largest speed over its span's width, `ε'` and `across` the same of the held parameter (`2 q (w_max / w_min) 2 R / g`, `R` the net's reach from its first point, `g` the end span's width); × (1 + γ₈) | the distance, at every parameter, of a rational edge from the lift of the stored degree-1 rational pcurve along a rational boundary: on a piece in one span of both, the Möbius map `λ = r s / ((1 − s) + r s)` keeps the boundary's points and multiplies its weights by `r^i`, and two sets of positive weights whose ratios lie in `[m, M]` have basis functions within `M / m − 1` of each other, relatively; the pcurve's coordinates are convex combinations of its stored ones (the proofs are in the module's and the fns' docs) |
| `eval::boundary_reparam` (`certify`) | `(certified_distance(edge, R) + 2 e + δ p D) (1 + γ₈)`, `R` the spline of the pieces of the boundary on `[γ_k, γ_(k+1)]` at the pace of `[τ_k, τ_(k+1)]` (knots `τ_k`, multiplicity `p`); `e = γ_(12 (I + 1)) · 2 M` (the boundary's Bézier decomposition, `I` insertions, `M` the largest coordinate of the boundary's and the edge's nets) `+ γ_(8 p² + 8) M` (the blossom at the two ends of each piece); `δ = γ₂` the rounding of a local parameter `(γ − κ_j) / (κ_(j+1) − κ_j)`, `D` the largest difference of consecutive Bézier points of any span | the distance, at every parameter, of an edge from the lift of the pcurve `(g(t), v₀)` with `g` piecewise linear through `(τ_k, γ_k)` (any monotone points, however found): a polynomial's restriction to an interval has Bézier points that do not depend on the pace, so each piece is the blossom of its span's points at the interval's ends and `R` is exactly the lift; every piece in one span of the boundary (a breakpoint at each interior knot `g` passes); a computed local parameter is within `δ` of the intended one, which moves a point by at most `δ p D` (`p D` bounds a Bézier curve's derivative); the net's rounding moves a point by at most twice its per-coordinate error (the proof is in the module's docs) |
| `offset::construction::bernstein::Bounded` (`product_rounding`; `sheets::own_frame`, `RegularityForms::certified`, `tangent_certified`) | a product γ_K \|a\|∞ \|b\|∞, K = 2(d_u + d_v) + (d_u + 1)(d_v + 1) + 7, plus \|a\|∞ e_b + e_a \|b\|∞ + e_a e_b; a sum, both raised to its degrees, γ_(K+2) of the summands' sizes plus their e; a derivative γ_2 of its own size plus 2n e; a quarter γ_(d_u + d_v) of the size plus e; each × (1 + γ_16) plus 2⁻¹⁰²² for underflow; the move to the patch's frame, one fused multiply-add a coefficient, γ_1 of the moved net; the range comparison γ_8 of the two sides; the tangent bound R = q0 − q1 (x2 + c²) / (2c), its own rounding as above, plus γ_2 max \|q1 (x2 + c²)\| / (2c) for c² and 1 / (2c), compared with γ_4 | each coefficient of the shell's regularity forms q0, q1, x2 off the exact forms of the patch's net as the Bezier decomposition computed it (a running error bound, [14, §3.3]), e an operand's bound; each form's range is widened by its bound before a patch is certified, and a form with a coefficient or bound that is not finite certifies nothing |
| `nurbs::srf_deviation::certified_rational_distance` (`hull_bound`, `piece_bound`) | the move to the rational surface's frame rounded once a coordinate (a fused multiply-add `x − c w` for a homogeneous one, a subtraction for the polynomial one's), γ_1 of each moved net's largest coordinate; the Bézier cutting γ_(12 (I + 1)) of twice each moved net's size (its largest coordinate or weight); N = A' − W Q and W raised as `Bounded` counts them, an overflowed coefficient refused; a point (\|N_ij\| + 2 e_N) / (W_ij − e_W), its length by `norm_up`, × (1 + γ_4) | the distance at every parameter of a rational surface S = A / W (positive weights) from a non-rational P (a refit): on each common Bézier patch S − P = N / W_e, a convex combination of the points N_ij / W_ij where every W_ij − e_W > 0 (a patch quartered up to 4 times, 4096 a call, while above the caller's tolerance) |

In `precision_floor`, D is the stations' term (a foot within L_u η_u + L_v η_v of its root,
η = `STATION_STEP` (1 + max |knot|), L the support's derivative bounds), M the net's size about the
centre of its box and G its weight ratio. The bound is taken in the round's own frame: the round is
moved by minus the centre of its net's box before it is certified, so the floor follows its size,
not its distance from the origin. At part scale (a round and knots of tens of millimetres) it is
about 1e-10, nearly all of it the stations' term; the rows' is about 1e-14.

### 4.5 Accepting a span, and what a refusal means

`blend::fillet_section::certificate::gn_certify_span` certifies one span between two stations
against a target. It tries levels 0 to 6: at level L the span is cut into 2^L pieces, each piece's
end stations solved, each piece enclosed (§4.3) and its Hermite remainder bounded by
h⁴/384 · max |c''''|. A level whose bound is under the target certifies the span. Once the least
possible value at the pieces' middles is over the target no finer level helps, and the bound so far
is returned so the caller halves the span (`section.rs`, #2312).

A refusal is a statement about the construction, not a failed tolerance: no net with these spans
is proved within ε of S. The caller refines (more stations) or refuses the operation, naming the
cause and, where one exists, the size that builds. A refused net is never kept with a larger ε.

Re-certification runs the same proof on a stored net. `ProceduralBlend::recertify`
(`blend::fillet_section::recertify::recertify`) solves each span's stations again from the
definition, rebuilds the span's Hermite rows H, bounds |B − H| on the net's piece by control nets
and |H − S| by `gn_certify_span`, and refuses the net where the sum with one floor passes ε, where
a piece runs across a station, or where a foot crosses a support's knot line between two stations.
A net that is not proved in its own frame is tried in others, each starting at the span the last one
failed on. A level's bound is never under its bound on two of its pieces, so where a level failed the
next is looked at first on the two pieces where it did, and taken whole only where those are within
ε: a net that cannot be proved is refused without most of its pieces, and a net that can be keeps its
proof.
`recertify_faces` does this for every blend face of a body, as a body rebuilt from a record must be
before its faces are operands. A kernel remembers each re-certification it finished
(`Kernel::recertify_memo`, on with `memoize_curve_caches`), keyed on every bit of the blend's
record and on the kernel's tolerances and fixes: a record read again on that kernel, its blend
unchanged, gets the answer the proof gave, which is the answer running it again gives. Only a
finished proof is kept as an answer, never a refusal or a cancel; that a net's proof ran to its end
and did not prove it is kept apart, so the same net is refused again without running it. Writing a
body to its record keeps its faces' certificates there too (`face_definition`): every blend face of a body is certified (§7 inv. 1) and
its record rebuilds bit for bit (inv. 9), so a record a kernel wrote is read back without proving
its blends again. A body's arrays weigh every point, so a net made without weights, as a chamfer's is,
is read back with weights of 1: it finds its proof only where that was made with room (every span
from its own pieces, none at the last level), and is proved again otherwise. An exact round and an offset sheet's net are kept the same way, the offset's bound
proved once for its writer and its reader.

### 4.6 Worked example: a patch on a sphere

`eval::sphere::surface_on_sphere` decides whether a NURBS surface lies on the sphere of centre C
and radius R, on its control points alone.

1. **The identity.** With homogeneous control points (H, W), the surface is on the sphere exactly
   when F = |H − CW|² − R²W² vanishes identically. F is a polynomial spline of twice the degree in
   each parameter.
2. **Bézier pieces.** Each interior knot is raised to the degree by Boehm insertion (private
   `cuts`, `insert`) [15]. On each piece F is in Bernstein form, and it vanishes exactly when every
   coefficient does: the decision is on coefficients, never at sample points, and no weight is
   divided out.
3. **Each coefficient** (i, j) is a sum of binomial-weighted products of the piece's homogeneous
   points (`Coefficient::add`), divided by C(2p, i) C(2q, j).
4. **Its rounding** is bounded term by term: each h = H − CW carries the inputs' errors (the knot
   insertions, γ_6 per pass of the largest coordinate) and its own two roundings; the products,
   sums, binomials and division add γ_(8 + 8·degree + terms) of the terms' magnitudes
   (`Coefficient::finish`).
5. **Acceptance.** A coefficient is zero when |f| ≤ `ON_SPHERE_REL_TOL` (R max W)² + e, both finite
   (private `within`). The geometric part is at the sphere's own size, the same wherever the sphere
   is; the fork's (R + |C|) form grew with the centre's distance and, at |C| = 1e5 and R = 3,
   admitted a net millimetres off.
6. **Refusal.** The first coefficient off the sphere is named with its value and bound
   (`EvalError::Invalid`); a non-finite point or a non-positive weight is `Unevaluable`. A NaN never
   passes: every test is written to accept.

`curve_on_sphere` is the same for a curve. `BallPatch::is_on_sphere` and
`BallPatch::is_curve_on_sphere` (`surface/ball_patch.rs`) call them, and the Ball corner's
`CornerDefinition::recertify` checks the net and every loop curve with them. The tests are in
`eval/sphere.rs` (`a_great_circle_arc_is_on_its_sphere_near_and_far`,
`hostile_numbers_are_refused`) and `tests/wr697_ball_patch.rs`.

### 4.7 Certify geometry off

`Kernel::certify_geometry` (on by default) is a caller's choice per call. Off
(`Kernel::uncertified`), the constructions that refine an approximation until a proof holds decide
it by sampling the definition instead, and nothing they build is refused for want of a proof:

- **A blend's net** (`section.rs`, private `certify`): the stations are placed as before (knot
  lines, the solver's stations), and each span is halved while its sampled error is over the
  target (a tenth of the tolerance). The error is the largest distance, at a quarter, half and
  three quarters of the span, between the span's Hermite rows and the section solved there,
  compared as rational sections at nine points across, and between the feet's uv Hermite curves
  and the feet, on the forms the station solve evaluates; times two (`SAMPLED_SAFETY`). It is
  stored as the bound and the blend is marked (`ProceduralBlend::is_uncertified`). The mark is
  the kernel's own, in memory: a record carries no mark, and a caller that kept which faces it
  built so says so when it reads the record again (`adopt_unchecked_definitions`,
  `solidcore_convert::brep::to_kernel_unchecked`), and the blend is marked again. Over the benchmark designs and the fillet rig the net's largest distance from
  its definition on a 33 × 33 grid was at most half the bound so stored.
- **A Coons corner patch** (`face_sided_patch`): the seam check's readings at its stations stand
  for the proved lower bounds, and a candidate the readings take is not proved too.
- **A variable round's skin between its stations** (`fillet_intersector.rs`, `skin_splits`, #15256):
  a span its nine samples against the section's envelope pass is kept on them; the Bernstein bound
  of the span against the interpolated ball family (`skin_bound::span_bound`, §7.6) is not proved.
  Spans the samples fail are split as before.
- **An offset sheet** keeps the bound its construction proved (`certified_offset`), not proved
  again on the sheet (`sheet_bound`).
- **A UV trim's raise of its edge's tolerance** (`trim_raise_distance`,
  `sampled_trim_raise_distance`): the trim's distance from the edge curve is sampled instead of
  enclosed (`sampled_trim_gap`: the ends of 32 even pieces of the edge's interval and of four
  pieces of each knot span of the trim and of a B-spline edge curve, each projected onto the
  curve by Newton steps), and the tolerance left covers twice the largest distance seen; a
  lowering below the drop's raise also needs twice the sampled distance of the edge's other
  trims, and of the curve to its untrimmed faces, within it. A trim whose samples fail is proved
  as with the setting on.
- **Reading a record:** a stated bound is taken as it is (`ProceduralBlend::recertify`, an exact
  round's in `definition_surface`, an offset sheet's), and no proof is remembered
  (`Kernel::recertify_memo` holds only proofs).
- **An exact round is proved where it is built, as with the setting on** (`ExactRound::recertify`):
  it keeps its definition only where its net is on the class's surface, an identity on the
  net's control points that costs little. Taken unproved, a net off that surface was kept with
  a bound of 0 and no mark, and the first reader that certifies refused the body (T-4533).

A marked blend is never refused, whatever the reader's setting: its bound is taken as stated until
something asks for the proof (`ProceduralBlend::prove`): within its stated bound, else within
`UNCERTIFIED_CEILING` times it (the bound then the one proved, as `rebound` bounds an edited net),
else not proved, and the caller decides what that means (an export warns). `prove_in_place` keeps
what it proved and clears the mark. A certified blend reads as before.

### 4.8 The feet of a line beside an axis

A curve is dropped square onto a face by a trace that steps along the curve
(`drop_and_trim_curve`). The trace measures its error at the curve and takes no step where the
curve runs within 3° of the surface's normal. Beside the axis of a cylinder or a cone, a ball's
middle or the middle of a ring's tube neither works: at a distance d from it an error e at the curve
is e R / d on the wall, and a straight line runs along the normal nearly all the way.

`Beside` (`query/line_beside_axis.rs`) takes these lines over, chosen by their place alone: a
straight line that comes nearer the axis than a tenth of the radius, but not as near as 1e-7 mm,
where its feet jump to the other side. On these four walls the foot F of a point has a closed form.
The feet become cubics H from foot to foot, and with L the line and t(s) a cubic that runs its
parameter from end to end, the gap

    D(s) = F(L(t(s))) - H(s)

is enclosed over each stretch I of s in D(m) + D'(I) (I - m), m the middle of I (§4.2). A cubic whose
stretches are not all within the tolerance, less the rounding of putting the cubics together as one
curve, is made again as two. So every foot is within the
tolerance of the curve, and every point of the curve within it of a foot. Curved lines, and walls
without such a closed form, are still traced.

## 5. Exactness classes

Every face is in one of three classes:

| class | meaning | ε | kinds |
|---|---|---|---|
| **exact** | B is S; proved by an identity on control points | 0 | analytic forms; `ExactClass` rounds, and chamfers and weld beads (the chord with a sagitta) between planes; `BallPatch`; Swept, End and Setback corners; Natural extensions of analytic kinds and ball patches |
| **certified** | B is within a proved ε of S | > 0, stored | `ProceduralBlend` (traced spines, Gⁿ sections, radius laws, rounds on rounds); `ProceduralSweep`; Mixed corners (the construction's tolerance); B-spline extensions past a side (§6) |
| **refused** | no B is proved within the bound | none | the construction returns a typed error naming the cause and, where one exists, the size that builds |

One kind is not in a class yet: a foot blend's section face (a weld bead's on curved faces,
`blend::foot_blend`). Its feet are proved between its stations (Krawczyk on the foot
equations over each piece, `generic-blend.md` §2.5; at a tapered or rounded end only where the legs
are at least a quarter of the full ones), each on the branch of its support's section that leaves
the root along the face where the leg holds over the piece (not in a shaped end's zone): a chain
of Krawczyk boxes over the leg, `t` over the piece and the distance `ρ` from the root over each
step (the first to an eighth of the leg, each further one a quarter longer than its start's
distance from the root), from the root (in `(S − e)/ρ` near it, from 64 times the bound on the
root's own gap from the support) to the toe, two boxes joined by the branch's point where they
meet (proved to rounding, strictly inside both boxes' regions, each of which holds one root
only), the last joined to the foot's own box the same way (`FootBlend::prove_chain`); and the
corner's rise `(n₁ × n₂)·e′` keeps one sign over every piece of the joint (its own pieces,
`FootBlend::prove_rise`), so the corner read at the stations stays an inside corner between them. The chord's net (sagitta 0) is proved: on
each span between two stations it is the cubic Hermite through the feet and their rates, and its
distance from the section is bounded by the Hermite remainder `h⁴/16 · max |a_4|` from the feet's
Taylor series enclosed over the span (`FootBlend::feet_series`, solved order by order from the
foot's equations in intervals), plus the stations' and the rates' distance from their enclosures
and a rounding floor, within the fit tolerance (`FootBlend::chord_net`). An arc's net (a
convex or concave bead) is proved the same way on its five rows in homogeneous form, the rows
in their algebraic form (apex `m + h (e′ × c)/|e′ × c|`, corners the apex `∓ c (1/4 + h²/L²)`,
weight `1/√(1 + 4h²/L²)`) as series from the feet's, its bound `(E_p + |S − c₀| E_w) / W`
over the rows' point and weight bounds and their least weight (`FootBlend::arc_net`). Where a
span's series are not enclosed (a support with no NURBS form, a foot's box across a knot line
of a free-form support), and in a tapered or rounded end's zone (its legs and sagitta change
along it), the net is still checked at samples, 0.01 mm at the midpoints between
its stations, and is not certified.

There is no fourth class. A face that is none of these (a bare NURBS a blend made) is a defect, and
`blend::definition_check::bare_blend_faces` lists it. The kinds still bare are named in the ledger
`crates/solidcore/tests/data/blend_definition_ledger/` (today `offset.md`: the offset of a round is
an offset surface of its net, #2487; `exact-round.md`: a conic fillet of the circle class;
`chamfer.md`: a distance and an angle held beside a curved face, whose definition has no record), which only shrinks; `tests/issue_2489_blend_faces_are_definitions.rs`
fails on a bare kind not listed, or a listed kind that no longer appears.

**Exact to rounding is enough.** The floors of §4.4 are the rounding of computing the numbers at
part scale. A gate compares with them, or with a closed form, at part scale; it never asks for
less than the floor (no gate below about 1e-10 at tens of millimetres), and it never chases a
residue the floor already explains. Where two results differ inside the floor, they agree.

## 6. The exact extension

![A face's surface continued past its side: the joint, the extension and the reach.](definitions-and-certificates/extension-reach.svg)

*Figure 3. Look at the joint: left of it the face's own net is kept, right of it the extension carries its bound, and it reaches past where the neighbour's offset meets it by one offset distance.*

### 6.1 The construction

`Surface::extended_by_distance` (`surface/extend.rs`) continues a surface `distance` past one side
of its face box. It replaces upstream's extension, which estimated its distance, fitted the
extension by least squares and removed knots within a tolerance, moving the source's own part; that
code is not ported. The surface's B-spline form (an analytic kind's only once proved on its label)
is worked on its homogeneous net, one row along the extended direction at a time, as one of four
`Continuity` kinds:

| `Continuity` | construction | across the side |
|---|---|---|
| `Natural` | the boundary span's polynomial continued on the homogeneous rows: a conic stays on its conic | the surface itself |
| `Tangent` | the boundary piece mirrored: L C(b − s), L the linear map of R⁴ fixing the lifted mirror plane | C1 |
| `Curvature` | the Tangent mirror with its second row solved from the C2 condition, in closed form | C2: curvature continuous |
| `Ruled` | each row continued by the homogeneous line H_n + sD, one ρ for every row, degree-elevated to one span; past the reach of rows whose end weight ratios differ, the ruled surface S + s S_u in the form (HW + s(H_u W − H W_u), W²) | C1, straight in s |

### 6.2 The joint

The source's net and knots are kept bit for bit. The end knot stays at multiplicity p as the joint,
and the extension's spans follow it; no knot is removed. So over the source's box the result is the
source (`Extended::source` = 0, proved), and a face keeps its trims on it. The one exception is
`Ruled` past the reach of rows whose end weight ratios differ (a variable round's sections): one ρ
leaves such a row's line ending at a finite point, so an ask it cannot reach takes S + s S_u, of
degree 2q along the side, and the source is written in the same form, its homogeneous points times W. It is the same surface
with the same parameters, so a face keeps its trims, and `Extended::source` is the rounding bound of
that product, not 0.

Every weight of the result is positive, which proves w > 0 on it. For `Curvature` the homogeneous
surface is C2 across the side, so the surface is curvature continuous where w > 0 (test
`curvature_is_curvature_continuous_across_interior_knots`, `surface/extend/tests.rs`).

### 6.3 The distance and its refusals

The extension parameter is solved (bracketed, then Illinois false position) so that the length
across the side at its middle is the distance. That length is measured, not estimated:
`Surface::length_across_side` (`surface/side.rs`) returns an `Across`, a certified `Bracket` with
its truncation and rounding parts. The solve stops when the enclosure is within
max(1e-9 d, its own width) of d, with the truncation part at most 1e-9 d and the rounding part at
most 1e-6 d. `Extended::extension` is the extension's own certified bound against its construction.
Where it is the smaller, `Ruled` counts each leg coordinate ρH_n − H_(n−1) at its own rounding,
carried out to the extension's end, rather than at its terms' size: the product's fused remainder, with the difference exact by Sterbenz's lemma (or
one more rounding of the leg), and ρ's own rounding (the division's residual over w_n) times
|H_n|. Bounding the leg by its terms' size instead held a short rational arc far from the origin to
the part's size times p e / h: the shell's 1e-4 offset round 17000 out, ruled 3000, came to
4.9·10⁻³ against the 3·10⁻³ allowed (5.0·10⁻⁴ at its own and ρ's rounding), and was refused as `NotExact`.

An extension that cannot be made exactly is refused with `SolidError::ExtendRefused` and an
`ExtendRefusal`, naming a distance that works: `WeightVanishes` (a weight would not be positive),
`PastPole`, `PastApex`, `OverATurn`, `NotExact` (the length could not be measured to the stop).
`OverATurn` holds on the B-spline route too: Natural keeps a row on its last span's conic, and where
a side's edge row is proved one ellipse's arc (each piece on it to the rounding of the affine map
that takes it to the unit circle), the extension stops at the turn that row leaves open, naming the
length across there. A row not proved so goes on as before.
A sheet trimmed within a closed cylinder has no turn left open in its surface, so its limit comes
from its own boundary: `trim_extend::turn` reads the arc from the edge moved to the first ruling of
the sheet it would meet, before anything is built, and only where that arc is certain.
It stops 21 of the body's tolerances short of that ruling: nearer than 20, ten times the tolerance a
record of the body holds, sewing the sheet's faces again joins the two edges.
A curve's proportional extension (§6.7) refuses with `LengthNotMet`, naming no distance: the
growth asked was not bracketed or found, or its certified enclosure is not within 1e-7 d of d.

### 6.4 Extended by the definition

- **Analytic kinds.** `Natural` on a plane, cone, sphere or torus is the same analytic widened
  (`Surface::continued`, `surface/continued.rs`), its label exact, ε 0.
- **Procedural blends** (`surface/extend/blend.rs`) are extended by S, not B. Across the section,
  the chord or circle continued is the same chord or circle; the net is continued Natural, and its
  distance from S past the old range grows in closed form by Chebyshev's extremal property [13]:
  |S − B|(t) ≤ ε T_m(x) (max W max V)/(min W min V), m the sum of the section's and the net's
  degrees. The two sides across are extended in turn; each grows from the ε and the t range of
  the blend as it stood before the first of them (its net is kept there bit for bit), and the
  result's bound is the larger of that growth and the bound the first side proved. Grown from
  the first side's bound instead, the second side's would compound the two growths (a G² round
  of a box shelled 2 inward: 7·10⁹ where each side's is 5.6). Along the spine, the definition gains a new station and the net gains one span of the
  construction's, certified by `gn_certify_span` and joined at multiplicity 3.
- **Ball patches** (`surface/extend/ball.rs`) continue their own net Natural; the identity
  |H − Cw|² = R²w² is polynomial, so it holds on the continuation, and the result is certified on
  the sphere.

`Surface::extended_sides` (`surface/extend/sides.rs`) extends several sides in turn, each on the
box the sides before it left, and reports a `SideExtension` per side: a closed direction, a
collapsed side (a pole or apex), an unbounded plane side or a revolution's side round its axis is
left and said so.
A B-spline side whose edge row is proved one ellipse's arc is extended Natural up to a quarter of
the turn the source leaves open there, as an analytic's round its axis, and said so (`UpToLimit`).
A side refused as `NotExact` with no distance named (it stands far out on the sides before it) is
refused naming the longest of d/2ⁱ at which every side extends.

Round the axis of a cone, cylinder, sphere or torus (a revolved circle arc too) each side turns on no
farther than a quarter of the turn the source leaves open, so its two sides never lap. A caller that
knows how far round its work goes names it: `Surface::extended_sides_to_hold` takes runs (`AxisRun`,
from a point over the source to a point past a side, the short way round). Runs that end within the
reach a side has without them change nothing. Where one does not, let aᵢ be the turn the runs take
past side i and l = open − a₀ − a₁. Side i then turns aᵢ + l/4. Every run is held, and the two sides
together stay l/2 short of lapping. A side with a run is turned on in arcs of a quarter turn at most,
each a new span of the analytic's own rows joined at a full knot: the source's last conic continued
Natural reaches its parameter's infinity short of half a turn. Runs that leave nothing open are
refused as `OverATurn`.

### 6.5 A caller keeping its face's own net

A caller that keeps a face's UV trims on the extended surface needs the face's own parameters,
not a re-parametrised analytic. `Surface::extended_sides_keeping_parameters` extends a plane too by
its own net (a B-spline on the plane's parameters), as cones, spheres and tori always are, so the
face's trims still land on it. `extended_sides` widens a plane as a plane, keeping its kind for a
caller that intersects with it. The offset executive takes the keeping form with `Ruled`
(`offset/offset_executive/p1.rs`, `get_create_extended_surface`).

A torus so extended is a B-spline with no torus label: its parameters past the source's box are not
a torus's. `TorusForm` (`surface/extend/analytic.rs`) reads the torus off such a form, proved on its
net by `lies_on`, and extends it again from the torus's own data, round its tube up to all that it
leaves open. A second Offset Face or Transform Face carries the wall on this way.

### 6.6 The derived reach

How far to extend is derived from the geometry, not a chosen multiple. For an offset,
`offset::offset_executive::reach::extension_reach` computes how far past its face each offset face's
surface must reach for its neighbours' offsets to meet it: at an edge between F and G with unit
normals n_F, n_G (c = n_F · n_G) and offsets d_F, d_G, the meeting's foot lies past the edge by
r = β (n_G · m), β = (d_G − c d_F)/(1 − c²), which is d cot(α/2) for equal offsets (α the sector
angle). The face's reach is the largest along its edges and at its corners.
`record_extension_reach` adds one offset distance, so each meeting crosses the extended surface's
side rather than touching it.

A local operation still extends by upstream's 2.5 radii of the bounding sphere
(`topology/brep/local_operation.rs`, `set_extension_bound`): beside faces that do not move, a
derived reach is zero and the operation has no offset to add past it.

### 6.7 Curves

Curve extension on main is still upstream's `Curve::extend_by_dist` (`nurbs/crv_adv`,
`N_CrvExtendByDist`), whose `Cmax` case fits its length and removes knots again. That extension
is not in the exact class.

The proportional extension, `Curve::extend_keeping_proportion` (`nurbs/crv_proportion.rs`,
`CurveExtension::Proportion` in solidcore-ops), keeps the knots, degree and weights and stretches
the control polygon along itself from the pinned end. Its stretch is bracketed by doubling (the
arc length is not monotone in it where the polygon turns back) and solved by Illinois false
position on the middles of certified length enclosures. The arc lengths of the curve and of the
result are enclosed per Bézier piece: the chord below and the control polygon above (corner
cutting, which holds for positive weights too); for a polynomial piece also a third-order bound
from its squared speed q (Taylor's theorem about q's mean, with q's mean, its variance and its
Bernstein hull computed exactly up to counted rounding); for a rational piece also a bound from
its derivative; the tighter taken at each end. A polynomial piece's rounding is counted once per
halving as a change in length, not carried into every piece below it. Pieces are halved until
each enclosure is within d/4 · 1e-7, and the result is returned only when the enclosures differ
by within 1e-7 d of d. The margin is
relative to d, not to the curve's length, so no growth short of d (1 − 1e-7) is returned; a growth
too small for the lengths to resolve is refused (`LengthNotMet`, §6.3). It moves the curve over its
old domain, so it is not an extension of the curve in the sense of §6.1; what it certifies is the
length.

## 7. Invariants

A reviewer checks each of these on a change that touches a definition, a net or a bound:

1. **A face's B is certified against its S.** Every face with a definition has a stored ε and a
   proof: an identity for ε = 0, an enclosure otherwise. No net is stored with an estimated bound.
2. **S answers final questions.** Intersection points, projections, the model check and continuity
   grading read S, or B only inside a `NetScope` that asks for at least ε.
   The volume enclosure reads round definitions between NURBS faces
   (`definition_box::section_enclosable`). It uses the arc rows for a circular section with a
   constant radius or one linear radius span. The linear law requires an exact NURBS form for
   both supports and proof on the support pieces its feet reach. The law defines the span
   outside its ends only when continuation is enabled. For a constant-radius Gⁿ section with a
   fixed thumbweight, one rational form in t takes the feet's jets to the section. At the equal
   area thumbweight the form follows w(s), which is enclosed from the feet as the certificate
   encloses it, so the form's rows become series in s. The net's
   longitudinal domain must map onto the leader, and the feet and trims must stay in the
   supported domains. A round whose definition cannot be enclosed at a point or along a trim
   is read on B. The sign of a body's volume (the solid test and
   the local operation's gate) reads every face on its net B first, so it decides on the body
   as stored, and reads those rounds on S only where the nets leave the sign undecided; until
   the enclosure widens the other certified faces by their ε, it reads them on B.
3. **A refusal names the size that fits.** A construction that cannot be certified returns a typed
   error with the cause and, where one exists, the largest size that builds (`FitSize`,
   `ExtendRefusal`'s distance), computed from the cause's geometry, never by building again.
4. **No uncertified fit, no tolerance widened.** A net may come from a fit only where it is then
   certified against S (the path sweep); a failed certificate refines or refuses, never raises ε
   or loosens a test's expectation.
5. **Every bound includes its rounding,** as γ_k of the operations it counts (`nurbs::math::gamma`),
   taken in the object's own frame so it follows the object's size.
6. **No sampled certificate.** Decisions are made on control points, Bernstein coefficients or
   interval enclosures; a check at sample points proves nothing.
7. **NaN refuses.** Every acceptance test is written to accept, so a comparison with NaN fails, and
   a non-finite input is a typed error.
8. **Records are files.** A definition persists as plain data: the database type
   (`PROCEDURAL_BLEND_TYPE`, `ProceduralBlend::read_from_db`) and the serde records of
   `surface::procedural_blend::record` (`ProceduralBlendRecord`, `ExactRoundRecord`,
   `CornerRecord`, `OffsetDefinitionRecord`, `BlendOffsetRecord`), every number as stored.
   An offset sheet's definition (`S + d n` of its base, its bound and its map) is rebuilt and
   certified again on read (`OffsetDefinition::recertify`, the net's bound proved from the stored
   numbers alone); a net the certificate refuses refuses the read, and the bound a writer stores
   is the one a reader proves from the same numbers. A chord with a sagitta (a weld bead's) has no record
   yet: `exact_to_record` refuses it (`Unsupported`) rather than write it as the flat chord.
   A chamfer whose setbacks hold at every station has a record (`ChamferKindRecord::Setbacks`)
   but no construction yet: reading one is refused, never read as offsets.
   `convert::rebuild`, `exact_rebuild` and
   `corner_rebuild` make the definition exactly and certify the net again before it is an operand
   (or take the proof the kernel already finished for the same record, §4.5).
   A weld bead's foot blend is a record of its own kind (`FootBlendRecord`: supports, sides,
   leader and piece, legs, sagitta, spans, ends, a shaped end's leg law, tolerance, motions,
   net); `foot_blend_rebuild`
   makes it and compares the net with its rebuild, to rounding (invariant 9 does not hold for it
   yet: its feet are solved again, and its arcs' weights come from trigonometric functions).
9. **A record rebuilds bit for bit.** Written, read back and rebuilt, a definition evaluates as the
   one written; evaluation is a pure function of the definition, and the station memo keys a
   definition by its identity (`DefinitionIdentity`), and the one kernels share by its content, so
   two threads agree with one bit for bit.
10. **Motions move the definition.** A transform moves S with B and adds its rounding to ε;
    a motion a definition cannot follow (`KeptDefinition::follows`: a sweep under a non-uniform
    scale) drops it rather than keep a wrong one.
11. **An extension keeps its source.** Over the source's box the extended surface is the source,
    net and knots bit for bit; `Ruled` past the reach of rows whose end weight ratios differ keeps
    the surface and parameters within `Extended::source` (§6.2).
12. **Bounded work.** Certificates run fixed loop counts (8 Krawczyk steps, levels 0 to 6, budgets
    on cells and mirror steps) with no recursion, and poll the kernel's cancel token. The Gⁿ
    section's certificate (`fillet_section::section`) halves at most 15 spans per first span (four
    full levels of halving; first spans are the solver's stations and the knot-line crossings)
    plus 128 (`GN_HALVINGS_PER_SPAN`, `GN_HALVING_BUDGET`). A round of halvings that would pass
    that budget, or a certificate past the fork's 4096 stations, is refused as not certified
    (`BlendFailure::NotCertified`). It names no size: invariant 3 names one only where the
    cause's geometry gives it. The budget counts spans, so a model scaled with its tolerance,
    which makes the same spans, gets the same budget. With the tolerance held, the solver placed
    more first spans on larger copies of the tightest measured rounds, and the budget grew with
    them. A budget predicted from each span's own bound is not enough: a round whose ball's
    offset tube nearly collapses converges at its bounds' h⁴ rate once its spans are proved, so a
    convergence budget allows its whole cost.

## 8. If you're stuck

**A net is refused on recertify.** Run `ProceduralBlend::recertify` and read which term failed:
|B − H| (the stored net is not its rows: was it edited, cut across a station?), |H − S| (the span's
certificate), or the floor. Compare ε with `ProceduralBlend::precision_floor`: a floor near ε means
the round is far from its frame's centre or its weights are badly spread.

**A span does not certify.** Find which step proves nothing in `gn_enclose_over`: q ≥ 1 means the
span is too long for one preconditioner (more stations); K(X) never inside X means the box is too
small or the root is near-singular (an event of the trace: [generic-blend.md](generic-blend.md)
§3). Check whether a foot crosses a support's knot line inside the span.

**A coefficient is "off the sphere" or off its quadric.** The error names the piece, the
coefficient, its value and its bound. A value just past its bound at a large coordinate is a
rounding term undercounted (§4.4); a value far past it is a net that is not on the surface.

**An extension is refused.** `WeightVanishes` and `NotExact` name a distance that works; ask for
it to see the extension, and look at the weight ratio across the side (`Ruled` past both forms'
reach, or where the product form has no B-spline).

**What to measure.** Distances to S (not to B), exact volumes, seam angles, counts of spans,
stations and Newton steps (`BlendCounts`, machine independent). Never timings.

**Tests that pin each part:**

| part | tests |
|---|---|
| the blend definition, its record and rebuild | `tests/wr698_procedural_blend_definition.rs` (`a_definition_goes_to_data_and_back_bit_for_bit`, `a_net_off_its_definition_is_refused_on_rebuild`, `evaluating_on_two_threads_equals_one_bit_for_bit`) |
| the Gⁿ certificate | `blend/fillet_section/certificate.rs` tests (`two_plane_span_bound_is_zero`, `cylinder_plane_span_bound_is_the_closed_form`, `a_box_across_a_knot_line_is_enclosed_piece_by_piece`); `tests/issue_2690_uv_bound_stretched_face.rs` |
| exact rounds | `tests/wr669_exact_round_classes.rs`, `wr669_exact_conic_rounds.rs`, `wr669_exact_nodal_quartic_round.rs` |
| corners as definitions | `tests/wr697_ball_patch.rs`, `wr697_swept_turn.rs`, `wr697_end_and_join.rs`, `issue_2343_curved_setback.rs`, `issue_2360_mixed_corner.rs` |
| the sphere certificate | `eval/sphere.rs` tests |
| the screw sweep's bound | `surface/procedural_sweep.rs` tests (`the_lift_error_bound_is_its_maximum`, `the_offset_error_bound_holds_and_is_tight`); `tests/screw_sweep.rs` |
| every blend face a definition | `tests/issue_2489_blend_faces_are_definitions.rs` and its ledger |
| the exact extension | `surface/extend/tests.rs` |

## 9. References

1. R. L. Bishop. There is more than one way to frame a curve. *The American Mathematical Monthly*
   82(3) (1975) 246–251.
2. H. E. I. Dahl, R. Krasauskas. Rational fixed radius rolling ball blends between natural
   quadrics. *Computer Aided Geometric Design* 29 (2012) 691–706.
3. Filkins, Tuohy, Patrikalakis. *Engineering with Computers* 9 (1993) 49–62.
   doi:10.1007/BF01198253
4. C. M. Hoffmann. The problems of accuracy and robustness in geometric computation. *IEEE
   Computer* 22(3) (1989).
5. C. M. Hoffmann. A dimensionality paradigm for surface interrogations. *Computer Aided
   Geometric Design* 7 (1990) 517–532.
6. D. J. Jackson. Boundary representation modelling with local tolerances. *ACM Symposium on
   Solid Modeling* (1995).
7. R. Krawczyk. Newton-Algorithmen zur Bestimmung von Nullstellen mit Fehlerschranken.
   *Computing* 4 (1969) 187–201.
8. K. Makino, M. Berz. Taylor models and other validated functional inclusion methods.
   *International Journal of Pure and Applied Mathematics* 4 (2003).
9. R. E. Moore. A test for existence of solutions to nonlinear systems. *SIAM Journal on
   Numerical Analysis* 14(4) (1977) 611–615.
10. A. Neumaier. *Interval Methods for Systems of Equations*. Cambridge University Press (1990).
11. R. E. Moore, R. B. Kearfott, M. J. Cloud. *Introduction to Interval Analysis*. SIAM (2009).
12. M. Peternell, H. Pottmann. Computing rational parametrizations of canal surfaces. *Journal of
    Symbolic Computation* 23 (1997) 255–266.
13. T. J. Rivlin. *Chebyshev Polynomials*, 2nd ed. Wiley (1990).
14. N. J. Higham. *Accuracy and Stability of Numerical Algorithms*, 2nd ed. SIAM (2002).
15. W. Boehm. Inserting new knots into B-spline curves. *Computer-Aided Design* 12(4) (1980)
    199–201.
16. L. Piegl, W. Tiller. *The NURBS Book*, 2nd ed. Springer (1997).
17. W. Wang, B. Jüttler, D. Zheng, Y. Liu. Computation of rotation minimizing frames. *ACM
    Transactions on Graphics* 27(1) (2008).
18. G. Farin. *Curves and Surfaces for CAGD: A Practical Guide*, 5th ed. Morgan Kaufmann (2002).
