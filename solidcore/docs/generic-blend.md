<!-- SPDX-License-Identifier: Apache-2.0 -->

# The generic rolling-ball blend

This page describes the blend that is replacing SMLib's fillet code step by step: what it builds,
how, why it is built that way, what is merged, and what is open. It is written for a reader who
knows blending surfaces and is new to this code. Numbers in brackets are references (end of page).
This is solidcore's design page for the blend. The construction began in the SolidCraft fork of
SMLib, whose construction ended on 2026-11-02 (v1.1.0-alpha); solidcore is based on SMLib and
carries the blend forward on its own path (§9). Every issue named here is a solidcore issue; each
links back to where its work started.

Contents:
1. [Purpose and the one rule](#1-purpose-and-the-one-rule)
2. [The construction](#2-the-construction)
3. [Events of the trace](#3-events-of-the-trace)
4. [The exact classes](#4-the-exact-classes)
5. [Design decisions that shape behaviour](#5-design-decisions-that-shape-behaviour)
6. [Status](#6-status)
7. [Case gallery](#7-case-gallery)
8. [For contributors](#8-for-contributors)
9. [Where it comes from, and how cases are reported](#9-where-it-comes-from-and-how-cases-are-reported)
10. [References](#10-references)

---

## 1. Purpose and the one rule

**One construction for every pair of faces.** A round, a curvature-continuous round and a chamfer
of any edge, between faces of any kind, are built by the same steps: a spine, two rails, a section,
and the events met along the way. Corners, ends and overflows are events of that one trace, not
separate algorithms chosen by the shape of the input.

**Failures are fixed in that construction.** A case that fails is a defect of the construction,
fixed where the construction is wrong. It is never fixed by a point solution for that case, a
fallback to the old code, or a chain of methods tried in turn until one returns something. The old
fillet code had all three: an analytic try-chain for the surface, fourteen vertex kinds and twelve
corner classes chosen by edge counts, and a march into tangent points. Each step of the rework
deletes one of them.

The other rules follow from that one:
- every result is exact or certified (§2.4); nothing is fitted and then hoped to be close enough;
- a blend that cannot be built is refused with the size that would build (§3.5); the user's
  geometry is never changed silently;
- the design is grounded in the published literature, cited here.

The order of the work follows the survey's own order of the problem [46]: spine and rails, then
section, then vertex blends.

## 2. The construction

![The rolling ball between two faces: the offsets meet in the spine; the ball's feet are the rails; the section joins them.](generic-blend/rolling-ball.svg)

*Figure 1. One cross-section of a round between faces F1 and F2: the offsets O1 and O2 meet in the
spine m; the ball of radius r centred on m touches each face at its rail; the section joins the rails.*

### 2.1 Spine and rails

Take a blend of edge e between faces F1 and F2, with outward normals n1, n2 and radius r, constant
or a law r(t).

- **Spine.** m = O1 ∩ O2, where Oi = Fi + r·ni is face i offset towards the blend [6, 37]. With a
  radius law the offsets move with r(t); the spine is defined implicitly and traced by marching with
  the law [7]. The solver's existing station solve (Newton on both offsets) is kept; what changes is
  what is made from its points.
- **Rails.** ρi(t) = m(t) − r(t)·ni at the foot point: the ball's feet. A spine point's parameters
  on Oi are its foot's parameters on Fi, so the rails cost no further solve. The rails are all the
  rolling ball fixes [6, 14].
- **Cut.** Each face is trimmed on its rail. The pcurve is the spine's parameters on the offset.
- **Chamfer.** The same construction with the contacts at the setback distances, joined by the chord. The
  offsets are constant along an edge, converted from its sizes at one wedge; edges of one size on a
  tangent chain are one chamfer, so their rails meet: measured at the wedge of its edges between
  planes, where the sizes then hold all along, else at the narrowest of their wedges (on a closed
  chain the narrowest along each edge, not at its middle, which its vertices, a closed face's seam,
  place, #25530; on an open chain at the edges' middles), moved up as far
  as unequal sizes need so that no station folds at the widest wedge, enclosed along each edge.
  Where the wedge varies, those sizes hold at the reference wedge.
  Beside a curved face each distance is the straight line from the edge to its foot in the plane
  square to the edge: on the faces' circles where that section is the same all along the edge, and
  between a cone and a flat on the cone's own section at the edge's middle, from where the distances
  drift to the ends as the cone narrows (`blend::chamfer_section`, #38176).
  A smooth chain can also connect planar edges with different wedges. Each planar strip keeps
  its requested setbacks. For equal setbacks the curved strips solve for the rolling radius
  at each pair of support feet. The local tangent planes give the radius from their wedge and
  the requested distance. As the normals approach those of an adjacent planar strip, both
  constructions give the same radius and the same end chord.
  A distance and an angle hold the same way (`HeldAngle`): the distance d along one support and
  the angle a from it. With q the dot product of the normals towards the centre and
  s = sqrt(1 - q^2), D = s cos a - q sin a, the offsets are d (s sin a + q cos a) / D on that
  support and d cos a / D on the other. D and the second are positive where the angle fits the wedge.
  At a wall whose lean is the angle, the chamfer is square to the other support and the offset on
  the distance's is 0; past it that offset is negative (the normals at the two feet meet behind the
  distance's face). The solver's radius is therefore the other offset, positive wherever the angle
  fits, and each rail's offset is a signed multiple of it (`StationSize::scale`).
  They are held on an open edge and round a closed rim alike, wherever the faces' wedge changes
  along it (a slanted cut through a cylinder or a cone, a cross hole), as equal distances are
  (`prepare_sized_offsets`). Where a closed rim was held and can't be built so, it takes the offsets
  of its sharpest wedge, and is noted as narrower than asked if a setback then falls under nine
  tenths of its size there (`take_narrow_rim_chamfer`). A closed rim of one edge, or of edges with
  one narrowest wedge, whose widest wedge the angle closes no triangle at is not held in the first
  place: it takes the offsets of its sharpest wedge with no note. So does an open edge, wherever it
  can't be held.
  A rim that is one section all round isn't held: a ball cut by a plane is a circle, and where the
  ball's seams split it, its pieces' wedges differ only by the rounding of their ends. It is measured
  on that section, as a rim in one piece is (`one_exact_section`). Held, its sizes would be read on
  the tangent planes at the chamfer's edges, up to 28% off there.
  The proof of a held band can take a minute, and a later step may still refuse the chamfer. So a
  chamfer by an angle is tried with its held bands sampled first (`Kernel::trying_size`), and
  built with them proved only where that builds (`tried_first`).
  Beside a curved face the held chamfer is stored as its certified net: the record has no form for a
  held angle (`blend_definition_ledger/chamfer.md`).
  A second chamfer kind, setbacks held at every station (each foot a straight line of its size
  from the edge, in the plane square to it), is defined but not built: its record
  (`ChamferKindRecord::Setbacks`, its radius `RadiusRecord::Edge`, the edge as its leader) is
  refused when read. Its station, and the definitions it is built under (where stations
  cross, which root is the foot, ends and corners), are in
  `blend::fillet_section::setback_station`.

Every geometric quantity downstream (rails, sections, events, corner boundaries) is built from the
same exact spine points. The foot blend of §2.5 (weld beads) has no spine: its quantities come from
its leader, the joint edge itself, and its feet.

### 2.2 The section

The section joins the two rails. It is one of three kinds, chosen by its order n:

| n | section | surface |
|---|---|---|
| 0 | the chord, or the circular arc over it at a sagitta h | the chamfer and the flat weld bead (h = 0), a weld bead's section (h ≠ 0) |
| 1 | the circle of the ball between the rails | the exact canal surface, the envelope of the balls [35] |
| 2 to 4 | the Gⁿ section | Hartmann's blend between the rails [14, 17] |

![One cross-section of a square edge with the chord, the circle and the order-2 section on the same rails.](generic-blend/gn-sections.svg)

*Figure 2. The section family on one cross-section, both rails set back s: chord (n = 0), circle
(n = 1), order-2 section (n = 2, drawn without thumbweight).*

**The order-0 section may bulge.** Its chord can carry a sagitta h: the circular arc between the
rails whose middle stands h off the chord's middle, away from the edge for h > 0 (convex) and towards
it for h < 0 (concave); the chord is h = 0. This is a weld bead's section
(`surface::procedural_blend::bead::BeadDefinition`). With c the chord and β1, β2 the angles at
which the chord leaves the faces, a concave arc stays off the faces below (c/2) tan(min βi / 2) and
a convex one below (c/2) tan((π − max βi) / 2) (`BeadDefinition::bound`); a convex arc past
(c/2) tan((π/2 − max βi) / 2) leans back over its toe (`BeadDefinition::overhang_bound`). Between
planes along a straight edge it is a circular cylinder, an exact class (§4). The bound at a toe
only says how the arc leaves the toe. That is enough where the face's section (in the plane square
to the edge) lies on the material's side of its own tangent at the toe, with the other toe on the
bead's side of it: the arc leaves the toe into the bead's side of that tangent, ends there, and a
circle meets a line twice at most, so it meets the whole section at the toe alone, between the
edge and the toe and beyond the toe. That holds on a plane (the section is the tangent) and on the
outside of a cylinder, a cone or a sphere (the section bounds a convex region; where it bulges
towards the bead between the edge and the toe it still lies under its tangent at the toe). On any
other face (the inside of a cylinder, a cone or a sphere, a torus, a free-form face) a section that
curves towards the bead more tightly near the toe than the arc does comes back into a concave arc
between the toe and the edge, and beyond the toe it rises on the bead's side and can come back
across the toe's normal into a convex one (a bore's section in an oblique plane, a trough). There
the lines from the toe to every other point of the section round it are enclosed
(`ProofSupport::section_turns`: by the mean value the partials over a box of the face's parameters
give their slopes, with no curvature asked), and the angle at the toe is moved by as much as they
turn: min βi less the turn towards the bead for a concave arc, max βi plus the turn away from it for
a convex one. Below the bound of that angle the arc meets the section round the toe at the toe
alone, and lies in the corner between the two toes, no farther from the edge than the longer leg;
the rest of the face is proved to stay out of that corner, cell by cell (`FootBlend::sheets_clear`).
A half of a face of two takes its own toe's angle moved so, and the other face's line at the angle
there moved by that face's turns.
Where either is not proved (a trough tighter than the leg, a face that folds back over the bead), an
arced bead is refused as not built yet
(`FootBlend::arc_unproved`, `WeldGap::ConcaveNotProved`, `WeldGap::ConvexNotProved`). The other toe's side is read at the
check stations (on a plane it is the side the other face leaves the edge on) and enclosed away
from the tangent plane between them, so it does not change along a span; a joint where it does not
hold, such as a curved face that comes back through a plane's level within its leg, is refused the
same way.

A convex bead does not lean past its toes, except straight between two planes. On every other
joint a convex sagitta is bounded by the overhang bound, (c/2) tan((π/2 − max βi) / 2), enclosed
over each span as the concave bound is (`FootBlend::bound_over`): below it the arc leaves each toe
on the edge's side of the face's normal there. The bound is 0 where a toe is square or obtuse; no
convex sagitta is proved there and the bead is refused as not certified. Below the bound the arc
lies between the two toes' normals and on the bead's side of both supports' tangents, so another
face of the part reaches it only across one of those normals, between the toe and the point where
the two normals meet: a face that stands over the bead beyond a support's edge (an undercut lip, a
dovetail, a hem). At the check stations each of those two segments (no longer than the chord) is
solved against every face of the part, on a copy of it, and where the first face it meets past the
toe is not the other support the bead is refused as not built yet (`FootBlend::toe_normals_clear`,
`WeldGap::FaceBeyondToe`). That check is sampled along the joint, as the toes on their faces are.
One limit is known: straight between two planes the bead is the planar bead's, whose convex bound,
(c/2) tan((π − max βi) / 2), lets the arc lean back over the face past its toe, and nothing beyond
the toe is checked there.

**The circle (n = 1)** is the default round. It is stored as an exact rational circle: the rational
quadratic arc with middle weight cos(θ/2), θ the angle between the contact normals [6, 7]. It is
never an approximated arc.

**The Gⁿ section (n ≥ 2)** is Hartmann's construction [14, 17]: two curves, one on each face from
its rail towards the edge, blended by f(t) = (1 − t)ⁿ⁺¹ / ((1 − t)ⁿ⁺¹ + tⁿ⁺¹). The first n
derivatives of f vanish at both ends, so the section has Cⁿ contact with each face along its rail,
hence Gⁿ. Its n = 1 member is not the circle, so the circle stays the order-1 section and Hartmann's
family is used from n = 2 up. Two parameters shape it:
- **Thumbweight w** [17, 46], the fullness. Its default is **equal area**: at each station, the w at
  which the section removes the same cross-section area as the circle of that radius would there
  ((1 − π/4) r² at a square edge). Each station takes its own w from its own wedge angle, so the
  curvature round removes about the same material as the round of the same radius everywhere along
  the edge.
- **The faces' order-n jets.** The section is built from curves on each face whose first n − 1
  coefficients are the feet's and whose n-th is fixed by the face's n-th order data in the normal
  direction only (the tangential part is free under reparametrization [10]). So a Gⁿ round needs a
  Cⁿ face, not Cⁿ⁺¹: a G2 round is continuous on a cubic B-spline face, and the span certificate
  holds across its knot lines.

The section's contact order with its face is n + 1 in general, and n + 2 between planes. That order
gives the tangent-end laws of §3.1.

A **variable round** is the union of its balls (Figure 3). The ball touches the envelope along the
circle in the plane through the rails square to the centre line's tangent c′, not along the great
circle: its centre is shifted by −r r′/|c′| along the centre line and its radius is
r √(1 − r′²/|c′|²) [35, 7, 29]. The great-circle section is off the envelope whenever r′ ≠ 0 and can
cut through the balls [29]. The envelope is real only where |c′| > |r′| [35].

![Side view of balls along a centre line, their envelope, the touch circle and the great circle.](generic-blend/variable-round.svg)

*Figure 3. A variable round is the envelope of its balls. The section is the touch circle (accent),
shifted from the ball's centre; the great circle (dashed) is not on the envelope.*

### 2.3 The round stored as its definition

A blend face is stored as the system that defines it, following Hoffmann's dimensionality paradigm
[21]: more unknowns and simple equations, nothing eliminated, evaluated on demand [1, 41]. The class
is `SmProceduralBlend`, which derives from `SmBSplineSurface` the way the analytic surfaces carry
their identity on a net. It holds:

| field | content |
|---|---|
| supports S1, S2 | the support faces' surfaces, by value; a support may itself be a definition, nested to depth 3 |
| sides | ±1, the ball's side of each support |
| law | constant r, or a curve r(s) over the leader's parameter |
| order, thumbweight | n (1 circle, 2 to 4 Gⁿ) and w |
| leader | the centre line the stations are solved in; it fixes the u parameter |
| seeds | the stations' parameter curves, to start Newton |
| ε | the bound of the certified net |

Evaluation solves one station per point (Newton from the seeds, then derivatives order by order by
the implicit function theorem) and the section in closed form along it. The Jacobian is singular
exactly at the events of §3, so a definition never evaluates through an event silently.

One such event is reached by the definition itself: the point where the two contacts merge, for a
ball of one radius with no law on two supports that are not blends and share one height profile over
a plane: two tubes, tori or cylinders, whose centre lines lie in one plane and whose circles run on
one parameter, such as the rounds of one radius along two edges of a planar face's rim, whose mitre
is rounded in turn. There the normals agree and
`V1 = V2` is singular: the offset points' height is stationary in the tube's parameter. On such a
pair the height of `V` is one function of that parameter on both supports, so the station takes the
equality of the two parameters in place of the equality of the heights. It has the same roots on the
mitre's branch and stays regular up to and at the point, where the section's arc closes to nothing,
so the last span is enclosed and certified as any other
(`fillet_section/shared_profile.rs`). The pair is proved from the supports' forms: each lies on its
tube, with one plane and one radius for both, the profiles' weights and heights agree within
rounding, and the ball is inside both tubes or outside both. On any other pair a round whose rails meet at an end is not yet built as its definition.

The net B is a certified approximation of the definition S, kept beside it. B serves bounding boxes,
the surface cache, tessellation and display; final intersection points, projections, the model check
and continuity grading are solved on S. B is never an operand, so error does not stack under later
booleans: every edge on a blend face lies within its own tolerance of S, however many operations
follow [22, 20]. Only export flattens to B and carries ε, once.

**Kept as data ([#2388](https://github.com/tangency-labs/solidcore/issues/2388)).** A round
outlives the kernel's body as plain data, `surface::procedural_blend::record`: its supports by
value (a support as its NURBS form, the one its stations are solved on, labelled with its kind:
plane, cylinder, cone, sphere, torus or free; a round on a round as its own record, three deep at
most), sides, radius or law, order, thumbweight, leader, seeds, ε, the
map from the net's parameters, and the net, every number as stored. The record holds no maths and
moves into `solidcore-record` as it is (`docs/layers.md`). If a labelled support has no stored analytic
parameters, the reader derives its surface from the NURBS form. For example, it uses a plane's
corners or the circles of a revolved surface's rational quadratic rows. A cone or cylinder can
also store its placement, radius and semi-angle, since recovering the centre from a short arc can
amplify rounding error. The reader verifies that the NURBS form lies on the resulting surface.
On each Bézier patch, every coefficient of the implicit equation must vanish within rounding.
If the writer cannot prove the analytic surface by either method, it stores the form as a free support. A corner's net and a draft's
surfaces keep their label, which their records require. Rebuilding is exact, and the
net is certified again (§2.4) before the round is an operand; a net not proved within ε is
refused, naming its face. Evaluating S is a pure function of the definition: the station memo
keys a definition by its own identity, never by a kernel's count, so kernels on other threads
evaluating the same rounds agree with one kernel bit for bit. A second memo, which kernels share,
keeps the solved stations under what a solve reads (supports, sides, radius or law, leader, seeds,
and the kernel's tolerances), so a copy of a round, which has an identity of its own, takes them
bit for bit instead of solving them again.

Rounds of the exact classes (§4) are stored as their analytic or rational surface, with no
definition.

### 2.4 Certification

"Within tolerance at the span midpoints" is a sampled check, not a certificate [11]. The net is
certified per span instead: the error e = S − B is known to machine precision on the span's grid,
and between grid points it is bounded by the interpolation remainder with second derivatives
enclosed rigorously, S's from interval evaluation over the span box. Existence and uniqueness of the
station's root over the span box are proved by Moore's interval test on the Krawczyk operator
[32, 28, 33]: K(X) ⊆ X proves a root in X, and K(X) ⊆ X with ‖I − Y F′(X)‖ < 1 proves it unique.
Knots are inserted until the bound reaches a tenth of the zone tolerance. The bound stored as ε is
the achieved one, plus how far the stored net is from the Hermite rows it was made of (its control
points are divided out of the rows and rounded), plus three floors E, a forward error bound of
computing the rows (two floors cover rows computed again, one the rows the net was made of):

E = G (D + γ_K M), γ_K = K u / (1 − K u), u = 2⁻⁵³,

- D, the stations: Newton stops once its last step in each foot parameter x is at most
  10⁻¹² (1 + |x|); converging quadratically, the root is within that step, so a foot is within
  L_u η_u + L_v η_v of it in space, η = 10⁻¹² (1 + max |knot|) of the support, L its derivative
  bounds (the degree times the largest control point difference over its knot span, times the
  square of the weights' ratio when rational [48]); the jets and the centre move with the feet to
  first order;
- γ_K M, the rows: a control point of the net is a sum of at most 2(n + 1) products of the section's
  coefficients with the jets, a Hermite point (two operations), its division by its weight and the
  weight's scale (two): K = 2(n + 1) + 6 operations on coordinates of at most M, the net's size about
  the centre of its box (the round's own frame, below);
- G = w_max / w_min of the net: a homogeneous error divided by the weight.

E does not depend on where the round lies. At part scale (a round and knots of tens of millimetres)
it is about 10⁻¹⁰, all but 10⁻¹⁴ of it the stations' term: exact to rounding. A transform scales the
bound and adds the motion's rounding where the round now lies (six operations per homogeneous
coordinate, on its coordinates there). Where plain
intervals over-estimate, the remedy is a tighter enclosure [3, 4, 31], never a sampled check.

The net holds each inner station's knot three times. Its rails and their uv curves, the edges stored
on the body, hold it twice where they take one s-derivative either side of the station to their
rounding (the points either side and the station's lie on one line in the ratio of the spans, within
16 u of the sum of their sizes, `blend::fillet_section::form::c1_at`): there the station's point is
the one a third knot would insert, and they leave it out. The feet follow the leader's position, which
is C1, so a station keeps three only where a foot crosses a support's knot line, at the leader's
corners, or where the two sides differ by more than that rounding (2 of 235 inner stations on the rim
of a cap on two lofted fit-point splines, rounded with radius 2: 709 control points on each rail, 476
now). A rail is then the net's boundary row to rounding, not bit for bit, and its gap is the net's
bound plus its proved distance from that row (`ProceduralBlend::rail_distance`), so what it leaves out
is measured, not assumed. The net, its certificate and the seeds the definition starts its solves from
keep every station's row, so the definition's points do not move. A net holding the knots twice left a
corner of three rounds on a cone and a swept handle with a body that fails the pointer check
(`symmetric_3x2_mixed_corners_on_cone_handle_pick_nearest_extended_end`); the rails alone do not.

![A rail's control points A, the station's and B on one line, in the ratio of the spans h1 and h2: the station's knot is held twice and its point left out, put back by inserting the knot.](generic-blend/held-station.svg)

*Figure 4. A station held twice: the station's point (the open point) lies on the line from A to B
in the ratio h1 : h2, so the rail is C1 there and the point is left out.*

**Certified again.** A round rebuilt from its record proves its net within ε anew
(`blend::fillet_section::recertify`), as the Ball's sphere patch is checked to lie on its sphere.
The stations are the seeds' knots. On each span between two stations the stations are solved again
from the definition and the span's Hermite rows H rebuilt, as the construction builds them; the
certificate bounds |H − S| on the span, asked for what ε leaves; and |B − H| on each piece of the net
over the span is bounded by the two rational Bézier patches' control nets [48]: with points P_i, Q_i
and weights w_i, v_i, |B − H| ≤ max |P_i − Q_i| + max |Q_i − c| · max |w_i v_j − v_i w_j| / (min w ·
min v) for any point c. A net cut or reparametrized after it was built is a piece of the same
Hermite net, cut in homogeneous coordinates before the nets are compared. All of it is taken in the
round's own frame: the round (supports, leader, net) is moved by minus the centre of its net's box,
which rounds each coordinate once by at most u |x − c|, so the certificate's enclosures, |B − H| and
the floor follow the round's size and not its distance from the origin; a round moved, patterned or
mirrored is certified again within its bound. The net is refused where
the sum with one floor passes ε, where a piece runs across a station, or where a foot crosses a support's knot line
between two stations (the construction puts a station there).

### 2.5 The foot blend: weld beads

A weld bead is not a rolling ball's round: a leg gauge measures it straight from the root (the
joint line) to the toe, and both legs hold along the whole joint, on flat and curved faces
alike. The **foot blend** (`blend::foot_blend`) is that definition, a kind of its own beside the
rolling-ball blend, which it leaves unchanged.

- **Leader.** The joint edge e(t) itself, as its B-spline form in the edge curve's own parameter (a
  line or a conic by its stored NURBS form; an edge whose form runs in another parameter is
  refused).
- **Feet.** At each t, foot i is the point Fᵢ of support Sᵢ with (Fᵢ − e(t))·e′(t) = 0 and
  |Fᵢ − e(t)| = zᵢ: in the plane square to the leader through the root, at the leg zᵢ from it. Two
  equations in the foot's two surface parameters, solved by Newton to rounding.
- **Side.** Where the circle of radius zᵢ meets the support's section twice, the foot is the one
  on the branch leaving e(t) along the face: bᵢ = σᵢ·unit(nᵢ × e′), nᵢ the support's own normal at
  the root and σᵢ = ±1 the face's side. σᵢ is read once from the part, from the edge use's binormal
  at the middle of the edge, and kept; no station reads the part. Newton starts from e(t) + zᵢbᵢ
  dropped onto the support. Where that start ends on the other branch, finds no foot or does not
  converge, it starts again from the previous station's foot before the station is refused. A
  Newton that stops on the rim of the support's domain means the support ends within the leg (a
  periodic direction has no rim: its seam is not where the face ends).
- **Section.** The chord between the feet, or the circular arc over it at the sagitta h in the
  station's plane (§2.2), its bounds read at each station from the angles βᵢ at which the chord
  leaves the faces there.
- **Net.** Stations on every knot of the leader (at least four), doubled between them (at most
  2⁹ times) until the net holds the feet, the section's middle and the root within the weld's fit
  tolerance, 0.01 mm, at the midpoint between each two stations. That is a **sampled** check, not
  a certificate (§2.4): until the net is certified the foot blend's stated bound is the sampled
  tolerance.
- **Feet proved.** Over each segment the bead is built in (a span, or a quarter of a closed
  joint) the feet are proved by one proof (`FootBlend::prove_feet`). The build runs it before a
  station of the net is made; a size's search and a record's rebuild run it again. It reads the
  blend, the legs and the segment and nothing of the net, so the three agree: a leg or a sagitta
  named as the size that fits is one the build's own proof passes. Each side is proved on its own
  (`FootBlend::prove_side`): its own stations at the segment's ends and the leader's knots (at
  least four), its own pieces between them, its own halvings and its own test for a leg that
  grazes the face; of the other side only the leg enters, as a length. Over a
  piece T of the leader (at most an eighth of the smaller leg long, halved up to four times
  where needed) Krawczyk's test (`geom::krawczyk`) holds in a box on the support's NURBS form
  for every t in T at once, so the box holds one foot for each t and no other, and it holds the
  piece's end feet, found on the face's side: the foot between them is theirs, on its branch.
  The foot is taken as the straight path between the piece's end feet plus a correction δ (the
  unknowns), and the equations are enclosed in their centred form along that path,
  G(t̃) + G′(T)(t − t̃), with G′ = (w′·e′ + w·e″, 2 w·w′) and w′ = S_u u′ + S_v v′ − e′. That
  rate nearly vanishes where the path follows the foot. Enclosed apart, the toe's travel along
  the joint, and the leg times the joint's turn, would enter the Jacobian at their full size and
  no piece would be proved. A periodic support's box across its seam is cut there; past a
  non-periodic support's knots its end piece is continued. The corner's rise, (n₁ × n₂)·e′ with
  the supports' normals over the root's path, is proved to keep one sign apart from the sides,
  on pieces of the joint that no leg sets (`FootBlend::prove_rise`); each normal is enclosed
  over the box its support's form holds the root in for every parameter of the piece, itself
  proved by Krawczyk's test (`FootBlend::root_box`), not over the line between the piece's
  two ends' roots, which a root that curves on the form leaves. Where the rise is not decided the
  refusal is its own and names no size, so it cannot move a leg's fit. On the T-joint (4 mm
  legs) the whole joint takes 354 pieces, both sides counted, none halved. Along a joint that curves
  gently (a radius r over about five times the smaller leg z) the pieces are first tried up to
  sqrt(0.75 z r) / 8 long, as long as the joint's rise over the piece's chord lets the chain to the
  root start; one not proved is cut as above. In a shaped end's
  zone (below) the leg over a piece is enclosed between its ends' legs, the feet are proved only
  where both legs are at least a quarter of the full ones, and the chain to the root is not
  proved there (the leg changes over the piece): towards the tip the feet close on the root and
  the pieces (a share of the leg) on nothing, so the last part of the zone is sampled only.
- **The net's feet from the proof.** The stations of the net, and the midpoints it is sampled
  at, are not searched: each foot is solved by Newton from the path of the proved piece that
  covers it and must lie in the box the proof holds the foot in, to the solve's rounding
  (`FootBlend::piece_foot`). A solve that does not converge there, or a foot off the box, is a
  defect (`StationDidNotConverge`), never a leg too large: the leg's refusals come from the
  proof alone. A side whose support has no NURBS form is not proved and is searched as before;
  so are a shaped end's stations nearer its tip than its proof reaches.
- **Shaped ends.** A tapered or rounded end is a **leg law** (`FootRamp`), not a cut: over the
  end's zone, inside the span, the legs and the sagitta are the weld's times one share, down to
  the root alone at the tip. It is the leg distances that are scaled: each station's feet are
  solved on the supports at those legs. Between two planes that is the whole section scaled about
  the root; on a curved support it is a section of its own, not the whole one scaled. A
  taper's share falls in a straight line over a zone as long as the bead is high (the bead's middle
  comes down at 45 degrees; the zone holds a third of its prism, A L / 3). A rounded end's share is
  sin θ with the zone's fraction from the tip x = 1 − cos θ, over one bead reach R, so on flat
  plates each toe's outline is a quarter ellipse, R along the joint and that toe's own leg across
  it: a round of radius R where the leg is the reach (equal legs; with legs 3 and 5 the reach is 5
  and the shorter toe runs on an ellipse of 3 by 5). The zone holds 2 A R / 3; its net runs evenly
  in θ, where the toe moves smoothly to the tip (in the leader's parameter it would move as √x).
  The zone's length is measured by arc length on the whole section at the span's end (its height
  along the direction to the chord's middle, its reach from the root, at 65 points) and kept as
  the leader's parameters. The same law on every joint, plates included. The toes on their faces
  are checked under the law too (`FootBlend::toes_on_faces_except`): each station of a zone with
  the zone's own legs there, the zone the one a flat bead of the weld's legs takes (the
  shortest any sagitta gives: a concave arc leaves the height and reach at the feet, a convex one
  raises them), so no station's leg is below the bead's own and the check stays ahead of the
  sagitta; a station whose leg is below the smallest the body builds is passed over (its toe is at
  the root). The leg a refusal names is searched the same way, each leg tried with its own zones.
  On one part the toes are read at those stations only. Between them the strip from the root to each
  toe, under the law in a zone, is asked for its proof once the bead is built
  (`FootBlend::strip_unproved_on`); where it is not proved on its face the bead stays and
  `BeadNotice::ToeNotProved` names its joint and each place, or no place where the proof stopped at
  its limit of pairs (`STRIP_PAIRS`). A bead cut at a wall is asked too, but for the part the cut takes
  away, and one carried on to a mitre along its own joint.
  An opening under a toe (a notch, short or long, or the face's end over a part of the weld) keeps
  the legs asked, on one part and between two, and its place is told the same way, under a tapered or
  rounded end's toe too: a bead is refused with the leg that fits along all of the weld only where the
  toe is off its face all along (at the whole legs in the tapers too), or runs
  past an outer edge that lies at a slant to the joint and is on the face only inside that edge, which the
  face's boundary crossing the toe's line decides and not the stations, where what lies in the strip
  is not proved to fall away (a wall, a boss, a round the toe is carried over), and where the opening
  cuts the joint itself, a cut-out flush with the web's side among them, closed (a hole) or not.
  Where one part crosses a flat side of the other at an angle, the bead between the two with square
  ends is cut along that side: carried on past the joint where it would stop short of it, and
  taken off where it would hang over it (`side_cut`).
- **Body.** The bead is a body of its own: per span the section face, a strip on each support
  between the root and its foot, and square end caps in the stations' planes (a shaped end has
  none: its faces close on the tip's point), stitched and oriented. A closed joint is built in four segments, so no face runs a full turn; of a stitch
  on one, the span that ends at the joint's end and the span that starts at its start meet at
  the seam and are one piece, with no caps and no shaped ends there
  (`FootBlend::meets_across_seam`). The strips' root edge is the joint's own curve, not a fit
  through the stations, so another bead that ends on the joint meets it there. A strip on a
  periodic support takes its parameters on one side of the support's seam. The part is only read:
  its file is the same, byte for byte, whether the bead is built or refused.

**What the definition and its record store** (`FootBlendDefinition`, `FootBlendRecord` in
`surface::procedural_blend::record`), one per section face:

| field | content |
|---|---|
| supports | the two faces' surfaces, by value (NURBS forms with their kinds, as §2.3's) |
| sides | σ₁, σ₂ = ±1 |
| leader | the joint edge's curve as its B-spline form |
| interval | the face's piece a < b of the leader's parameter |
| legs | z₁, z₂ |
| sagitta | h: > 0 convex, < 0 concave, 0 the chord |
| spans | the weld's spans along the leader, as its parameters (a stitch is a list); the face's piece lies in one |
| ends | the end shape at each span's start and end: square, taper or round |
| ramp | where the face is a shaped end's zone, its leg law: `full` and `tip` (the face's piece's ends) and the shape; absent elsewhere |
| tol | the fit tolerance the net was made to |
| motions | the motions the net took, replayed on the rebuilt net (as a section blend's) |
| net | the face's net: a B-spline surface, or the NURBS form of the plane that carries the face |
| net_kind | absent for a B-spline net (such a record reads and writes as before); `Plane` where the face is a plane |

A weld's spans are asked as fractions of the joint's length and stored as the leader's parameters,
found by arc length. Square, tapered and rounded ends are built on any joint; a span shorter than its
two ends' zones is refused.

**Rebuild.** The definition rebuilds its net from itself alone: the stations solved again from the
stored supports and sides, the same refinement, then the motions. A record's net is accepted when
the rebuilt net is it in some orientation of the parameter square, the same degrees and knots and
its control points within 10⁻⁸ (1 + the net's size); a record whose legs, sagitta, sides, piece or
leg law were changed is refused. A flat bead's face that a boolean copies can be a plane (`Surface::copy_and_add_analytics`
recognises a flat net): the copy is that plane only where the definition's net is proved to lie in
it, every control point of the rebuilt net within the same 10⁻⁸ (1 + the net's size) of the plane
and its weights positive (`FootBlendDefinition::lies_in_plane`: a certificate, the convex hull, not
the recogniser's samples), and only where that rounding is not above the definition's tolerance (a
plane is never passed at a tolerance its check does not reach); otherwise, and for any other analytic, the copy stays the exact
B-spline. A plane's record holds the plane's NURBS form with the label `Plane`, and its net is
accepted on reading by the same certificate. A moved bead keeps its motions, replayed on the rebuilt net; its supports
and leader stay where it was made, so the definition names no support of the moved face
(`BlendRef::support` is none, as a section blend's). Only a rigid motion is followed: a scale
within 10⁻¹² of 1 on every axis (what `transform_matrix` passes for a rotation, whose rows' lengths
are 1 to rounding only) is kept and replayed; any other scale, or a mirror, moves the face without
its definition (the legs would no longer be the net's). Not bit for bit: the feet are solved again to rounding, and the arc's
weights come from trigonometric functions that round differently between platforms' math libraries.
The foot blend is a record kind of its own, not a field added to an older record, so no reader
that predates it can take a bead for a chamfer (as one that predates `ChamferRecord::sagitta` can,
§2.2). The part file (`FaceDefinition`) does not carry it yet: how it enters the format is open.

**Corners (#17916).** Beads whose edges meet at a vertex are each built alone and joined; beads
that meet no other are built together in one body, as without corners; the part is not touched.
Each bead's end at the vertex is read from the edge's own vertices (two edges may share both).
One weld can join several parts (`beads_among`: each joint an edge of one part, or a face of one
part and a face of another along the line where they meet): there beads meet where their joints'
ends lie within the weld's fit tolerance of each other (ends linked through others but not all
within it of each other are refused at the point, whatever the joints' order), a face is a part's
face (two beads share a floor on the same face of the same part), and the corners are built and
refused as below. Known limits there, as for the two-body bead: a bead between two parts is not
checked for faces beyond its toes, and its strips are proved over its spans under its ends' leg
laws, not narrowed to its wall cuts (stricter than needed, never looser).
Where two beads share a face at the vertex (the floor of two walls), the second bead's direction
away from the vertex on the first one's side of that face makes an inside corner, on the other
side an outside one: a sign, decided at zero, as the smooth case below is taken out first.

- **Smooth:** two edges running on at the vertex (a tangent line and arc, or collinear pieces,
  their directions within the angle zero) already share one square end: joined as they are, no
  piece.
- **Crossing (T27):** two beads that share no face at the vertex (lapped bars: one bead above the
  joint, one below, each between one bar's side and the other's face) cross there: each runs
  through whole, square at its end, and they are joined as they are (a union), no piece; where
  they overlap the overlap is counted once, and each keeps its own length.
- **Inside corner, 90 degrees or more:** the bodies joined as they are (a union). Flat equal legs
  at 90 degrees give the 45-degree mitre exactly; three beads at a corner (two on the floor, one
  up the walls' edge) are joined the same way.
- **Inside corner below 90 degrees:** each bead runs into the other's wall and is cut there by a
  block behind the wall (a difference) before the join: behind the wall's plane, or inside the
  wall's own cylinder where the wall is a rod or a tube's outside (T29). The block is sized from
  the legs of the bead it cuts: the bead's part behind the wall runs at most `lead / sin θ` from
  the vertex (`lead` the larger leg plus the sagitta's size), so the block is `4 lead / sin θ`
  deep and twice that wide each way. Where the bead runs on smoothly into the next (a tube's foot
  split by its seam) the next is cut as well, from the bead's other end on, until their lengths
  together pass that part, along material that runs on (a weld in spans has a gap at a bead's
  other end, and stops there). A run no longer than that part with no bead to run on into is
  decided from the cut itself, as the bound is a plane's: the bead's root leaves the corner in
  front of the wall, so a sliver along it always remains, and the last bead is built where a
  point of it at its other end (its root or a foot there, a free end, square ends asked) lies
  out of the cut by at least the least size the parts build (eight times the parts' tolerance
  or the kernel's zone tolerance, the larger, as for a leg). Otherwise, or where the run reaches
  a gap, it is refused. Only the toes inside the block are excused from the toe check:
  just what the cut removes, a face met farther along the toe's normal still counts. Each wall
  must be a plane or a cylinder holding its material inside, square to the floor where its bead
  meets it, to the weld's fit tolerance as at an outside corner: the block's size is a square
  wall's (behind a leaning wall a bead's part runs farther along it); other free-form walls are
  refused.
- **Outside corner, wrapped:** two beads wrap round it by default, the shared face (the floor) a
  plane, whose normal is the turning axis, positive about `u1 × u2` (the directions to the floor
  feet). The piece is a blended revolve (`sweep::blended_revolve`): its section changes from the
  first bead's end profile (the root, the floor's rung, the end section, the wall's rung) into
  the second's round the turn, so the beads may have different legs and lie on different faces
  (Q06). A wall whose foot stands out over its bead past the weld's fit tolerance (a wall leaning
  out) would carry the piece into the part near the walls' corner: both walls must then be flat,
  the part's corner (the block behind both walls' planes) is cut from the piece, and the weld
  reports `BeadNotice::WrapOnLeaningWalls` with the larger lean (Q287). A wall leaning away from
  its bead is refused. With the same profile at both ends the piece is a solid of revolution (a
  cone and planes for a flat bead; Pappus gives its volume).
- **Outside corner between two beads laid apart:** `corner_between` gives that piece alone, as a
  body, for two beads each with its own legs and its own face (an arc beside another arc or a
  chord, or two halves beside two halves or a chord). Each arc is taken as one rational quadratic
  piece, so two of different height blend with no crease. The corner may be rounded off by a
  cylinder square to the floor that both walls run on into: the piece then turns about its axis
  (the profile a radius out), and its wall is the cylinder exactly. Its flat ends are the beads'
  own end sections, so it unites with them face to face.
- **Outside corner, mitred:** asked for (`OutsideCorner::Mitre`, Q03), or the outside pair at a
  vertex of three or more beads (an L of sheets on a plate welded on both sides, its two beads
  on each sheet back to back): two beads of the same legs on each face, mitred to a sharp point,
  each carried past the vertex along its own joint and cut on the plane halfway between the two,
  straight joints between planes. The floor is a plane as for the wrap, the first bead's end
  section turned onto the second's by the angle between them (180 degrees less the walls'
  angle). The first bead's end profile (its root, its two rungs and its
  section) turned onto the second's has to meet the second's end profile within the weld's fit
  tolerance (0.01 mm), as every rung of a bead, the gap bounded over the whole profile
  (`turned_gap`): the roots apart, the rungs by their ends, and the two sections, rational curves
  on the same basis, by their control points' distance plus the spread of their weights' ratios
  times the section's reach from the root (a foot off the axis also stands lower, so the feet's
  offsets alone do not bound it). And each wall must be square to the floor where its bead meets
  it: the bead's foot on the wall stands over the root along the floor's normal, the two feet's
  offsets together within the same tolerance, read from the foot's place, not from the wall's
  normal there. The wall's rung sweeps a cone about the axis, which follows the walls' corner only
  where the walls are square there: two walls leaning alike turn one section onto the other
  exactly, yet their rungs' cone cuts into their corner. So a wall off square, or curved in its
  section and upright only at the foot, is refused.

The section faces keep their foot blend definitions through the joins and cuts (their records
are the whole edge's; the cut is the face's trim). With spans, a corner joins only the beads
whose span reaches the vertex (the first span starting there, or the last ending there), square
there whatever end shape the weld asks: tapered and rounded ends go on the chain's free ends.
Where fewer than two spans reach the vertex there is no corner: each end there is a free end
with the weld's shape, and the beads are united as they are. Refused, naming the vertex: an edge
with both ends there that its spans both reach; round an outside corner, a floor that is not a
plane there, a wall leaning away from its bead, a wall leaning out while either wall is not
flat, and for a mitre different legs or a wall off square to the floor; below 90 degrees, a
wall off square to the floor or neither a plane nor a cylinder; two beads that share both faces
without running on; two that share no face and leave the vertex the same way; and a bead no
longer than the bound on its part behind the other's wall that reaches a gap, or runs on into
no other bead and keeps nothing the parts build out of the cut at its other end.

**Refusals.** Every refusal is typed, with a size that builds where one is proved:

| cause | reason | class | fit |
|---|---|---|---|
| a leg below the smallest size the body builds (eight times its tolerance), on any joint of the call: checked first, as the planar bead's frame checks it | `SizeBelowResolution`, naming the edge and the leg | `InvalidInput` | none |
| a toe on its face's surface but off the face (classified on the face, at least 32 stations; a foot past a periodic support's seam moved into its domain first) | `NoRoomReason::LegPastFace` | `FilletTooLarge` | the largest leg on that side whose toes stay on the face (in a shaped end's zone under its leg law, with the zones of the legs tried), halved down (until the bracket is 1e-7 (1 + its upper end) wide), less the face's tolerance (a toe that far past the face's edge still classifies on it), as the exact bead's; 0 where it is below the smallest leg the body builds |
| no point of the face at the leg on its side (the face turns away or ends within the leg) | `NoRoomReason::NoToeAtLeg` | `FilletTooLarge` | a leg on that side at which that side's feet are proved over every segment of the weld (`FootBlend::leg_fit`: the proof the build runs, on the same segments, so a retry at it is not refused for that side's feet or their proof; the other side is not looked at, its refusal comes once this size is asked). First the largest leg that finds its toes, halved down the same way; that leg where the side is proved at it, else halved down from it on proved (at most 16 times, to a thousandth of the leg). Whether a side is proved need not grow with the leg, so the leg named is a proved one, not always the largest. None where no leg finds its toes, where none tried is proved, or where the leg found is below the smallest the body builds: that no leg builds is not proved (the feet are missed at sampled stations), so 0 is not named |
| the arc would cut into a face somewhere along a span | `NoRoomReason::BeadCutsFace` | `FilletTooLarge` | the largest sagitta below the bound: (c/2) tan(min βᵢ/2) concave; convex the overhang bound, (c/2) tan((π/2 − max βᵢ)/2), and straight between two planes the planar bead's, (c/2) tan((π − max βᵢ)/2). On a straight edge between two planes the bound is the same all along and the size is the planar bead's own, the float below its closed form (`BeadDefinition::bound`; evaluated in floats, not enclosed, so within rounding of the bound, as the planar bead's). On any other joint it is the float below a lower end proved for the bound's least over every parameter of a span (`FootBlend::bound_over`: Taylor models over the pieces the feet are proved on; within 10⁻⁴ of the least where the bound is known at some parameter of the span, further below where a foot runs along a knot line of its support or a limit of the search runs out), each span enclosed alone. The size named is the least over the weld's spans and over every joint of the call, naming the joint whose fit it is. The build reads each span's size the same way, so a retry at it is not refused for its sagitta; the legs and toes of every joint are checked before it. It is named only once the feet are proved over the weld's spans: where they are not, or no lower end above 0 is proved, the refusal is the proof's (`NotCertified`, or a station's own) |
| Newton does not converge from either start (a station of the proof), or a station of the net does not find its foot in the box of the piece it is proved over | `StationDidNotConverge` | a defect | none |
| a side's feet not proved over a piece after the halvings | `NotCertified` (`NoToeAtLeg` where that side's equations are near singular at an end of the piece: the toes on the leg's circle meet there) | `NotWithinTolerance` | none (where `NoToeAtLeg`: as its row) |
| the corner's rise not proved of one sign over a piece of the joint after its halvings | `NotCertified` | `NotWithinTolerance` | none |
| the net does not hold the tolerance after its refinements | `SkinPastStationCap` | `NotWithinTolerance` | none |
| beads meeting at a vertex in a corner not built yet (see Corners) | `WeldNotBuilt(BeadsMeetAtVertex)`, naming the vertex | `Unsupported` | none |
| a concave bead on a face where the bound at the toe is not proved enough: a face other than a plane and the outside of a cylinder, a cone or a sphere whose section turns too far round the toe or that folds back over the bead, or any with the other toe not on the bead's side of its tangent plane (§2); checked on every joint before any sagitta is read against its size | `WeldNotBuilt(ConcaveNotProved)`, naming the edge, the face and the toe | `Unsupported` | none |
| a convex bead on such a face of a joint that is not straight between two planes (§2); checked at the same place | `WeldNotBuilt(ConvexNotProved)`, naming the edge, the face and the toe | `Unsupported` | none |
| a convex bead, on a joint that is not straight between two planes, with another face of the part over it beyond a toe: the face crosses a toe's normal between the toe and the point where the two toes' normals meet (at the check stations, §2) | `WeldNotBuilt(FaceBeyondToe)`, naming the edge, that face and the point | `Unsupported` | none |

## 3. Events of the trace

The spine runs until it meets something known exactly. Each meeting is an event; each event is a
root of a scalar or a small system along the trace, solved where it is well conditioned.

| the spine meets | event | result |
|---|---|---|
| an end face's offset: the ball touches the end face E | End | the blend ends on E; its end curve is S ∩ E |
| an end face tangent to F along a seam T | tangent end | the end curve built outward from P (§3.1) |
| a smooth edge of its face, before the blend's end: the ball reaches the face beyond | transfer | the round continues on the face it reaches, as a piece of its own between two ball sections, and the End beyond the edge holds the two rail ends, known before the trace (`fillet_executive/session/support_plan.rs`). Built for a constant-radius round of one chain whose fixed face and end face are planes, whose reached face is a plane, and whose end face is clear of the ball sections at the smooth edges. Both rails may end at one ball where the blend's edge ends on the smooth edge crossed. Both rails may end at one ball where the blend's edge ends on the smooth edge crossed. A hop onto a curved face is made after the trace by the rail recovery where it can express it; other cases are open work (§6) |
| another spine | corner | Turn, Join, Ball, Roll-over or Setback (§3.2) |
| a smooth edge that only touches its edge, at a vertex both have (a pipe's foot on a dome touching the circle where the dome meets the tank's wall) | none | no corner, though more edges meet there than any corner kind takes: where the blend is refused with the vertex shared, the edge and the smooth edge get a vertex each at that point, and the round rolls over the smooth edge and back as beside it (`blend/chain_touches.rs`) |
| its face's boundary: the rail reaches a rim | overflow | the blend kept and trimmed at its crease (§3.4) |
| a face that cannot hold the ball | fold or room | refused, naming the size that fits (§3.3, §3.5) |
| the point where its two contacts merge, on the faces' continuations past the edge's ends | closed up | the trace ends there: the continuations only carry the blend to the faces that end it, and past that point there is no blend (the faces are tangent to each other there, and the offsets' intersection branches; `FilletIntersector::closed_up`). Within the edge it is the fading end of §3.1 |
| another blend's rail on a face both roll on, where their bands only meet | touch | where the rails' intersection proves a point: a vertex on each rail there, placed before the faces are made, so the face between them keeps one loop through the touch ([validity-and-tolerances.md](validity-and-tolerances.md) §4; `fillet_executive/session/touching_rails.rs`). A contact the intersection keeps as a range is not split yet, and bands overlapping by close to the tolerance can still fail where the rails are imprinted on the face (a R6 rail against a straight one, tolerance 4e-5: an overlap of 1e-5 builds, one of 3e-5 can fail) |
| an edge its face already has, all along it and nearer than the two tolerances together (a hole's rim, or an earlier blend's rail) | beside an edge | one place or two by the coincidence rule ([booleans.md](booleans.md) §5): within the larger tolerance the rail meets the edge's vertices as it passes them and the narrow face between closes up; past it the rail does not run along the edge and the face is kept (`curve_class/refused_vertex_run.rs`). An edge looser than the rail, or one the rail starts at a vertex of, is read by the sum of the two tolerances |
| a corner of the face it rolls on, passed by little more than the body's tolerance (the end of an earlier chamfer's flat the round is a hair wider than) | past a corner | a short edge past the corner, as for a longer piece. Where the blend is refused or built with the two vertices as one, it is worked once more at the tolerance that tells them apart, never finer than the body's own edges and vertices fit ([short_piece.rs](../crates/solidcore-blend/src/blend/short_piece.rs)) |

**A consumed straight riser.** For opposite concavity rounds on a straight step, overlapping bands do not imply
intersecting blend surfaces: keeping both original rounds can leave disjoint cylinders.
Successful ordinary blends, including rounds built in turns, keep their exact placement.
Only after that workflow refuses, two equal circular rounds of a certified straight prism
can consume a riser between
parallel square treads or concentric circular treads jointly: each round
stays tangent to its tread and the rounds touch each other. The concave round keeps
its ordinary contact with the tread and original riser; the convex centre is placed by
intersecting its tread offset with the circle of radius 2r about the concave centre.
Their meeting line may lie off the original riser. Their tread contacts must remain within the original tread extents;
otherwise the ordinary refusal stands. `FilletSession::consume_riser` owns the section
trace and installation. Ops calls it only for `BlendOptions::paired_riser`, which the app sets
once its own retries (rounds made one at a time, a flat face carried on) have refused too.
Unequal radii, curved runs, nonuniform
extrusions and solutions that meet a hole retain the existing refusal. With curved treads the
rails can instead coincide: concentric radii 11 and 12.5, joined by the line x = 47/16,
admit opposite unit rounds whose centres are (63/16, sqrt(32895)/16) and
(31/16, sqrt(32895)/16). The existing coincident-rail stitch joins these cylinders along
their common tangent line and leaves no riser face; this is contact, not band overlap.

### 3.1 The tangent end

Where an end face E runs tangent into the rail's face F along a seam T, both normals agree at the
rail's end P, and marching into P fails (the intersection residual's Jacobian vanishes there). So P
is solved as an event: the rail crossing T in F's parameters, a transversal curve–curve intersection
solved by Newton from the bracketing stations.

In coordinates at P, a along the rail and s along T, E stands off F by ½ Δκ a² and the section by
c sᵏ with k = n + 1. The end curve therefore follows **a ∝ s^(k/2)**:

| order | end curve at P |
|---|---|
| chamfer, n = 0 | a conic tangent to the rail |
| round, n = 1 | a straight branch of the node at P, from the second-order tangent cone |
| curvature round, n = 2 | tangent to T, curvature growing as s^(−1/2) |

![Plan view of the tangent end: the rail, the seam and the three end laws from P.](generic-blend/tangent-end.svg)

*Figure 5. The end curve leaves P with a ∝ s^(1/2), s, s^(3/2) for the chamfer, the round and the
curvature round. Each is built from P outward, never marched into P.*

No regular parametrization has unbounded curvature, so the order-2 end is held in t = √s: the end
curve and the round's end patch are B-splines in t with zero speed at P. In the regularized chart
v = t², a = α tᵏ, the end condition becomes ĝ(α, t) = ½ Δκ α² − c + O(t), regular at t = 0 with the
simple root α* = ±√(2c/Δκ), so Newton converges quadratically down to P. The tangent-end vertex is
first class: curve-dropping and face orientation take the first non-zero derivative there, and the
model check accepts the s^(−1/2) curvature growth at that vertex only. Where E osculates F (Δκ = 0),
the end is refused. A round fading to nothing (its two contacts merging) is singular in the round's
own system there: its trace starts at that end, where the ball's contacts are known to be the one
point, toward the round's next section, and is never marched into it.

**A tangent end at a touch.** The seam T may be one the model holds as a touch within its
tolerance: an end face a hair inside or outside F's tangent plane, joined to F along one line
([booleans.md](booleans.md) §6). P, where the rail crosses T, is then on S and λ0 off E along E's
normal n there, and S ∩ E misses P: with E inside by δ it reaches the rail √(2δ/Δκ) along it from P,
and with E outside it stops short of the rail. No curve from P is within the tolerance of that curve,
and the certificate refuses one (§2.4). Where |λ0| is within what the model allows between T and E,
the gap the edge check takes for T's tolerance and E's
([validity-and-tolerances.md](validity-and-tolerances.md) §5.2), the end is the rib of the standoff:
the point X of the section σ(t) of S with X + λ(t) n on E, λ(t) = λ0 (1 − ŝ^q), ŝ the section
parameter normalised to [0, 1] and q the contact order. It passes through P, where E moved by λ0 n
touches S and the end is a true tangent end, and it ends on S ∩ E at the far rail, so it runs between
the two vertices the model has; q ≥ k keeps a ∝ s^(k/2) at P. Every point of it is within
|λ(t)| ≤ |λ0| of E. It is built only where the rib of the surfaces as they are is not certified, and
is certified as that rib is, against E moved by λ(t) n at the section t; a standoff past what the
model allows is refused as before (`blend::fillet_geom::tangent_end_rib::Standoff`).

**A tangent end crossed at a small angle.** T is taken as tangent within the corner's angle
tolerance, so E may cross F along T at a small angle θ where it would touch it. Where E turns away
from the blend there, E stands off F by θ a + ½ Δκ a², and the round's end curve is the branch
through P of the hyperbola θ a + ½ Δκ a² = c s²: a = A (√(1 + (s/s₀)²) − 1), with A = θ/Δκ and
s₀ = θ/√(2 c Δκ). It leaves P along the section, not along the node's branch, and turns onto that
branch (its asymptote, which passes A behind P) within the knee s₀, on the radius r θ at P; as
θ → 0 it is the tangent end's straight branch. The end is still built from P outward, in the round's
own t = s, with its stations refined where the fit is off the curve: the knee is shorter than any
uniform spacing as θ → 0. This holds on analytic walls as on free-form ones. Against the whole end
curve the knee is a sharp turn, and the model check reads it as a kink where r θ falls below its
scale for the edge, a ten-thousandth of the curve's size. There the end rib's edge is cut where the
knee ends, at s₀: two edges on the one curve, each read at its own size, the geometry and every
tolerance as they were; a rib that passes as one edge stays one edge
(`blend::fillet_executive::session::end_rib_knees`). Where E turns into the blend instead, the
branch through P runs outside the round, and the end curve starts where the rail crosses E a second
time, 2A before P: that end is not built from P, and is refused.

**A tangent end on a wall held as two faces.** The face across the seam T may reach the rail's
other side edge only through a second face of the same wall: a cylinder cut at the level of the
face it stands on, or built in layers as two cylinders that agree within the model's tolerance.
Four edges then meet at the vertex: the blended edge, T, the other side edge and the cut between
the two wall faces. Where those two faces meet tangentially at the vertex along the cut, and the
surface of the face across T, continued as itself, holds the other side edge within the corner's
tolerance, the cut is no edge of the corner and the end is the tangent end on that surface, as on
one face (`fillet_corner::topology::wall_in_two_faces`). A face between T and the other side edge
that is not such a continuation only touches the blend, and the rail ends on T as on any edge.

### 3.2 Corners

One class, `SmBlendCorner`, classifies every blended vertex once and builds one of these events. It
never returns "no kind": a configuration the table does not name is a Setback.

| event | when | construction |
|---|---|---|
| **End** | one blend ends at the vertex | the end rib on the end face, S ∩ E; a tangent side is the tangent end of §3.1. At a vertex of mixed convexity the rib and the cap lie on E's surface continued past its side edge there. Round an axis that continuation is first a quarter of the turn E leaves open on each side; once the rails are traced, it goes as far round as the rails' ends, each found on E's surface closed round its axis (the crossing nearest the vertex), and never laps E (`fillet_corner/topology/nx1_end/reach.rs`). Where the two side edges lie on two end faces that meet at the vertex, in a straight edge or a curved one (two cylinders crossing in a mitre), the cap is divided along those faces' intersection run on past the vertex to S, and each part lies on its own face (`notch_split` in `fillet_corner/topology/nx1_end.rs`). It stays on one face where a curved end face cannot be continued exactly past the vertex, and at a concave end where the intersection does not run on into the blended edge. When it is divided, a variable round's S there is on the envelope of its balls. Where E is itself a chamfer's face and a constant chamfer between two planes ends on it within E's own length, E is continued only along its chords (`nx1_end/chord_end.rs`). Where the edge runs on smoothly into one not blended, the round is cut square to its edge at the vertex: the rails end on that plane, the end rib is S's section in it and the cap is its planar face. Not where a face of the edge closes to a point at the vertex against a face E that also meets the round's other face there (a chamfer narrowing to nothing where its top edge runs tangent into a cone's circle, E the cone): the rail on the closing face crosses onto E before the plane, and the round ends on E at the crest below. Without such an E (a ball's rim touching the face beyond at a point) the End stays at the smooth vertex. Nor does a face close there whose other edge leaves the vertex tangent to the blended edge and bends away from the face: the face goes all the way round the vertex (a plate's top at a post that touches the wall under its edge along a line, the air between wall and post closing to a point), and where the end face's edge is nearest the rail at the vertex, the round is cut square there. Where a rail never reaches its side edge (the edge dips towards the round and turns back short of the rail, so S ∩ E is an arch that never closes the trim) the round runs on past the vertex trimmed on E as far as the arch's crest, where E's edge is nearest the rail, and is cut square to the rail there: the rib S ∩ E ends at the crest, the rail on that plane, and the cap is the planar face between them and E's edge. The side edge is the one at the vertex, though the rail's end is looked for past its far end too. A run-on of E past that far end ends the round in the global merge only where the rail runs past it. The volume removed is continuous with the End whose rail reaches the edge; an edge that misses the rail by less than the cap can be built from is refused naming the radius whose rail it reaches |
| **Join** | two blends meeting G1 and continuing each other, or one closed blend meeting itself G1, every other edge at the vertex tangent, its faces meeting so closely that the two balls are one within the corner's tolerance (faces meeting at an angle a put balls of radius r a distance r a apart), so an upright edge a degree or two off tangent between them makes a Turn | one shared section, the first blend's. Where it lies over the second blend (the edges turning towards the face they share), it crosses that blend short of its end, and the blend is cut there, not moved onto it: its trim is the section lifted onto the blend, proved within the corner's tolerance of the section over its whole length, or the Join is refused (`blend_corner/proved_trim.rs`) |
| **Turn** | two blends sharing a face, turning at a sharp unrounded side edge (a boss base, a pocket's floor or rim; also blends meeting G1 where a side edge between their faces is sharp, such as a ruled loft's side edge at its rim), or at a vertex of four edges where an end face lies between the blends' other faces, or one closed blend meeting itself at an angle (a teardrop's tip) | **Mitre** (default) or **Swept** (option). The mitre ends at the rails' crossing, where the two blends touch and their traced intersection is not determined: two rounds of one radius on one plane, kept as their definitions, their other faces square to that plane, take it section by section, where the spines' offsets by one distance cross; which mitres do is read off the two definitions, and the mitre is proved within the corner's tolerance of both rounds or refused (`blend_corner/section_mitre.rs`) |
| **Ball** | equal rounds of one convexity on every edge at a vertex without setback. Four or more rounds can share a ball on a ring of planes or a ring of spheres | the corner ball's sphere |
| **Support change** | three equal constant convex rounds at a vertex of four edges, the fourth not blended and a straight smooth seam where a plane W runs into a cylinder Y; the face beside W square to Y's axis, the face H past Y a plane or a cylinder. A foot round that runs out on a rib's back at the plate's edge is one: H closes to a point there, and the ball still fits | the round beside W ends on its section at the seam. From there its ball rolls on over Y, a torus about Y's axis, to the first ball, within half a turn, that touches H too, and that ball's sphere patch closes the corner between the three rounds. Where Y or H is convex it has to be wider than the ball that rolls within it; a concave one can have any radius (`blend_corner/support_ball.rs`) |
| **Chamfer** | every edge at the vertex chamfered, each chamfer a plane between two planes, the chamfers of one convexity, or three of both convexities (Mitre only) | **Mitre** (default): the chamfer planes run on to their common point; or **Facet** (option): one plane through the rails' crossings |
| **Roll-over** | a convex round and a concave round sharing a face at the vertex, with no crossing to mitre on, every other edge at the vertex unblended | one Roll-over event runs the convex pass, then the concave pass: the convex round ends as it would alone; the concave round rolls over the convex round's surface and end face, and any overflow is trimmed at the crease (§3.4). The order is fixed by convexity, convex first, so the result does not depend on the order of selection. Every face is exact: the corner is a `Circle`-class torus where the convex round is a cylinder square to the end face, otherwise a procedural blend; the crease is certified with its pcurve (`crease.rs` of the Roll-over build). Until that build lands, this corner is refused with `CornerUnsupported` (`FilletErrorType`, from `session/trim_at_creases.rs`: "a corner's face between blends that add and blends that take off material"; `tests/fork_smlib125_open_setbacks.rs`) The notch (#23148) is a Roll-over too: the seam between the convex round's face and the face beyond it sharp and concave, and that face's edge with the end face sharp and convex (a rib whose slope starts at a block's front edge, or a wall flush with a plate's notch); there is no cliff, and the second pass is a plain pass of the chain, handed the first pass's faces. Where B1 and B2 continue each other G1 across V they meet end to end on F3; where they meet at a sharp angle, the second pass runs only where B1 left an end arc on E continuing B2 G1 whose free end meets a smooth seam on B1's face (`notch_chain_rolls_over`), its ball rolling over the convex round down to the seam. The second pass asked on its own also takes a concave round along the foot of a cylinder that stands through its end face (a tube above a fin's top whose root is rounded tangent into the tube): the cylinder is in B1's place, and the round has a cliff at each end (#19476). A seam of that cylinder is no event: where its vertex lies on the chain and the round has no whole section there (its rail leaves the end face at the seam's section), the pass turns the cylinder's face about its axis in its own copy, so the seam misses the chain, and gives the face its surface back afterwards, so the result's seam is on the input's ruling (#19505). |
| **Setback** | every corner not named above: unequal radii, mixed convexity with every edge rounded, any corner where G2 is selected, and three equal constant rounds of one convexity between planes at a vertex set back by a given distance (marked set back with no distance, such a vertex stays the N x N corner; a marked corner of rounds the Setback does not take, such as variable rounds or G1 rounds of mixed convexity, keeps the N x N corner's uncertified patch. A marked corner beside a curved face keeps that patch too until the curved Setback is the default; the design makes it a Setback, and the curved Setback of `blend_setback/curved.rs` is that step) | the setback hole and its certified fill: convex at a corner of one convexity, a saddle with a certified normal at a mixed one |

**An End on a ridge or in a valley.** Where four edges meet at the vertex, the blend's two side edges can lie on
two end faces that meet along the fourth edge (a corner guard's inner edge between two walls whose
ends are both chamfered). Each rail ends on its own end face. In the section square to the blended
edge, with the vertex the origin and u the edge's direction out of the part it runs along, the plane
of end face i stands at h_i(w) = −(n_i · w) / (n_i · u) over the point w. With b_0 and b_1 the unit
rays the two side faces leave the edge along, and g_i = h_0(b_i) − h_1(b_i), neither plane alone
ends both rails where g_0 and g_1 have opposite signs. On a ridge (g_0 < 0 < g_1) the end is the
lower of the two planes, and in a valley (g_1 < 0 < g_0) the higher one; an overhanging block's
corner over a box's is a valley as well, and so is the inside corner of a notch whose top edges are
chamfered (the back chamfer above the edge, the back wall below it). One plane carried on over the whole end closes a solid all
the same in a valley, of a slightly wrong volume. The end rib is two pieces, one on each end
face, joined at S, where the fourth edge's line continued past the vertex meets the blend: the ray
w* = |g_1| b_0 + |g_0| b_1, against the ball's circle or the chamfer's chord.
The cap is two faces cut along the line from S to the vertex
(`fillet_corner/topology/nx1_end/ridge.rs`). Built between planes, for a round of one radius and a
chamfer; the same construction serves a blend that adds material and one that takes it away. Where
one of the planes does end both rails (a side edge in the other end face's plane), the End stays on
that face.

**An End past a smooth edge.** Where a rail of the round crosses a smooth edge onto another
surface before the End, the end is planned before the round is traced: every crossing and both
rail ends are roots of scalar equations on the edges' curves, and the points where the end face
cuts the ball section at each crossing are circle-against-plane roots. The round is then one
piece per pair of faces its balls touch: the piece on the edge's own faces is the traced one,
each piece beyond a crossing is built by its exact class on the face it reaches, between the
ball sections at its crossings, and the last piece runs on past the end face, which cuts it in
the merge from the rail end on the fixed face to the rail end on the reached face. Where the
end face crosses the ball section at a crossing, between the section's two feet, the rail on
the fixed face ends on the end face before that section, and the end face cuts every piece
from the one that holds that rail end on: that piece from the rail end to the point where the
end face crosses its far section, each piece after it from one such point to the next, the
last to the rail end on the reached face. The rail on the fixed face is split at its end; its
run past the end and the later pieces' rails on that face lie behind the end face, off the
fixed face, so they bound the pieces until the merge cuts them away and are imprinted on no
face. The rule is the definition's: no ball of the round crosses a face of the body, so a
round never rests on a face's surface carried past the face's tangent line with the next. A
plan that cannot be certified, or a case outside the reach above (an end face that crosses
one ball section twice, or a cut by the end face that runs out through a third face, so that
the two rails end on different faces, among them), is not planned and is built as before. Two of the
certificates: an
edge is read as straight only where its curve is proved to be (an analytic line, or a spline
whose control points lie on its chord), never from samples of it; and the end face is clear of
a ball section only where the largest distance of the section's whole arc past it, the
circle's extremum along the face's normal or a foot's, is behind it by more than the
tolerance, so an end face that passes within the tolerance of a section between its feet is
not planned either. A root on a straight edge is worked out from a point of the line on the
edge: an unbounded line (a straight edge of a body read from its record is one) is held from
a start far outside the body, and a root worked out from there loses the digits that
distance takes. Each ball section of the plan is solved on its piece's supports, from the
plan's centre and feet, over parameters that hold those feet. The last piece is built up to
the section one radius past the farthest point of the end face's cut, and past the end of the
rail on the fixed face every foot on that face lies on its plane continued, as far from the
face as the cut runs: a length of the plan's, which no share of the face's own span bounds
(the trace's extension, half the support's span, is the wrong length for it, and differs
between a body as built and the same body read from its record or a STEP file, whose planes
span their faces alone). So a plane's parameters are grown to hold the foot and a radius
about it (`fillet_solver/p5/planned.rs`, `hold_foot`). Tests:
`a_round_whose_rail_crosses_a_smooth_edge_onto_a_plane_before_its_end_is_built_on_the_plane`,
`a_round_whose_end_face_crosses_a_ball_section_at_a_smooth_edge_is_cut_on_both_pieces`,
`a_round_whose_end_face_crosses_a_ball_section_is_the_same_on_a_body_read_from_its_record`
and their neighbours in `solidcore-ops/tests/tangent_rollover.rs` (module `strip_step`);
`a_round_of_4_2_beside_a_cove_of_4_under_a_leaning_end_is_the_definition_s`,
`a_round_of_3_2_beside_a_cove_of_6_of_a_block_read_back_is_the_definition_s` and their neighbours
(module `cove_under_a_leaning_end`).

A round that rolls right across a flat strip whose end edge is rounded too leaves nothing of that
edge between the corner and the strip's smooth far edge, and the corner's trace is refused. Rounds of
one radius are then built with the strip out of the body: the wedge between it and the cylinder
beyond, carried on to the wall, lies behind the ball, so it is joined on (or cut off, where the
cylinder curves away) without changing the result, and the end edge and its neighbour become one
arc. The plan is the kernel's (`blend/strip_under_round.rs`): a strip of four edges between a plane
wall and a cylinder along it, with plane ends, those the wedge stops flush with square to it. It
is asked before anything is built, and a round that leaves any of the strip has no plan. Tests:
`solidcore-ops/tests/tangent_rollover.rs` `a_corner_s_rounds_past_a_flat_strip_build` and its
neighbours.

An end that is not planned, whose rail passes the far end of its side edge and rolls over a
smooth edge there, wholly before the end face, ends on the edge between the face reached and
the end face; the rollover after the trace finds that point. A straight side edge gives the
rail a stand-in end on its line until then; a curved one gives none, so the rail's traced end
stands in and the end rib waits for the rollover (`EndEdges::AwaitsRollover`). Where the
rollover does not solve that end, the stand-in is dropped and the round is refused. Not built:
a smooth edge that ends on the round's own edge, at the end's vertex, where the rail's face has
no edge with the end face. Tests: `solidcore-ops/tests/tangent_rollover.rs`, module
`seam_beside_a_slanted_end`.

**An End whose end face runs on into the next face.** A slot through a plate and the wall on it, the
wall's upright edge rounded: the plate's top S closes to a point between the slot's rim and the foot
of the upright's round F, and F runs on smoothly into the wall H. A round of the rim that is wide
enough passes the far end W of F's foot on S, and its rail ends on H's foot, so no one face holds
the End. F and H are one smooth surface along their seam. The rib runs on F from the tangent end
(§3.1) to the point where the round cuts the seam's line run on past W, and on H from there to
the rail's end; the cap is one face on each, split along that line. The point is in closed form: the
round of a straight edge between two planes is a cylinder, which a line meets in a quadratic. Which
End it is is read before the trace: W lies on the strip of S the round takes off, by more than the
corner's tolerance (`fillet_corner/topology/nx1_end/run_on.rs`). At a cusp the Roll-over's second pass
then runs on along both ribs. Not built: a round of a curved edge or on curved faces, a varying
radius, a curved seam, and an End whose other rail passes an edge of its own face before it reaches
the end face. Tests: `solidcore-ops/tests/blend.rs`
`a_slot_rim_round_ends_on_the_upright_s_round_and_then_on_the_wall` and
`a_foot_round_follows_a_slot_rim_round_that_ends_on_the_wall`.

**An End at the sharp closing corner of a wall.** The trace runs on past both ends of its edge. Along
the rim of one wall that closes on itself in a sharp corner it runs round again, so the round and
its rail pass that corner twice, a whole turn apart and equally near it. An end there is not
found by its point alone: the rail's two ends are the pair whose section runs beside the edge
(`rail_ends_on_one_pass`), and the two ends of the end rib lie on one pass of the round
(`ends_on_one_pass`). Test:
`a_rim_round_to_a_sharp_corner_of_a_closed_wall_builds_wherever_the_part_stands`.

![Plan views of the four corner kinds: mitre crease, swept torus, ball sphere patch, setback hole.](generic-blend/corner-events.svg)

*Figure 6. Corner events. Mitre: the rounds run on and are cut on their crossing, a crease on the
bisector. Swept: the section revolved about the side edge. Ball: one rational patch on the corner
ball's sphere. Setback: the rounds stop short and a 2n-sided hole is filled.*

- **Mitre.** Each round runs on to the other and both are trimmed on their crossing. A closed
  round meeting itself at an angle is split in two at the corner and its ends are mitred the same
  way: the mitre runs from where its rail crosses the side edge to where it meets itself on the
  face the ends share. Two equal cylinders meet in a planar conic on the bisector plane, built
  exactly. The seam is G0 by construction and graded G0. Two rounds whose edges share no vertex
  but end on one face beyond (the top edges of a block whose corners a sphere trims) are mitred
  where their rails, run on past those ends, cross on the face they share: the band check notes
  such a pair (`FilletSession::bands_crossing_past_ends`) where it is all that refuses, and ops
  builds the rounds in turns, so the later one runs on into the earlier one's face and the two are
  trimmed on their crossing, a mitre that ends on the face beyond (SolidCraft #22798).
  Along a chain of mitred blends a short edge between two others can be swallowed: on a face it
  shares with both, the line its band ends on crosses the line from its start neighbour past
  where it crosses the line from its end neighbour, so the neighbours' bands meet each other
  across it, in a crease above its own, which ends in a three-sided face under the point where
  the three blends meet. What each blend of a mitre takes off is its wedge's prism, and the corner
  is where the prisms overlap, so the chain is still their union: where every edge of the chain is
  straight between flat faces and convex, only convex edges meet its ends, each band lies on its
  own faces, and no vertex or face has all its edges blended, the swallow is decided from those
  lines before anything is built, and each edge's prism, carried along its line, is cut from the
  part as it was (`blend::run_out::plan_past_swallowed_edges`). Tests: `blend_room.rs`
  `a_short_edge_between_two_mitred_blends_is_swallowed_by_their_bands`, `blend_crossing.rs`
  `rounds_converging_onto_a_rounded_cap_build_past_the_cap_s_swallow`.
  The two long edges of a flat strip blended so wide that their bands into the strip together
  reach past its width swallow it, where the faces beyond the strip make a convex corner past it
  (between parallel faces, the executives handle the full round and the refusal past it
  while both rounds fit their other faces). Chamfers come here last. Rounds come here first
  because between uneven corners the executives can build one of the two rounds and leave
  the other edge as it was, without a refusal. A prism runs on along its edge's line, so a boss
  within it would be left floating and a part of the edge nobody picked would be cut (#36478).
  Either is therefore planned only where both edges end on the same two flat faces and the part
  falls away at every edge of the strip, the faces beyond it and the end faces that comes within
  the blends' section (`blend::run_out::plan_past_swallowed_strip`, `falls_away_within`): a hole,
  a pocket or a slot may go down there, nothing may stand there. Two rounds of one radius whose
  ball is clear of the strip roll off it onto the faces beyond, one round of the corner those
  faces' planes make, as if the strip were not there (`onto_faces_beyond`). Two chamfers, and
  rounds of two radii, meet in a crease along it, what their prisms take off together. What each
  prism takes is what it holds of the part between the end faces: its section's area times the
  part's length at the section's centroid, or less only where an opening goes down into it
  (`Takes`). The part must keep its number of solids and gain no shell (a closed void the blend
  opens is one less); otherwise the refusal stands.
  With other edges asked besides, each strip's pair is blended first and the others on what that
  left (ops `strips_then_the_rest`); an edge the strips' blends took away (a strip's end) leaves
  the refusal, as does one they cut back for a round, and for a chamfer that does not run on past
  the crease until it leaves the part (`volume_less_bars`). Chamfers refused so are cut together
  from the part as it was where each one's prism between the flat faces its edge ends on is known
  in the same way (`blend::run_out::plan_past_swallowed_strips`, `bar_between_ends`). What is left
  (strips side by side, a strip a notch splits) is cut together too, each blend no further than
  the flat faces its own pick ends on (`plan_past_overlapping_strips`, `RunOut::pick_span`), as a
  plain notched edge's blend ends at the notch.
  When a round runs off a face, building it first can put another round on its cylinder
  or remove the other pick. For convex straight edges with square ends, compare each pair
  of segments, including diagonally opposite picks. Cut the original sections together
  when their reaches overlap and one overflows, or when a rail reaches the far end of a
  meeting pick (`blend::run_out::plan_overlapping_rounds`), unless it ends there and the corner
  still rounds smoothly (`taken_up_smoothly`). Where every edge of a face
  is picked, the blend executives size its rim and close it where the rails meet, even
  if a round runs past a neighbouring face. At a three-edge corner, equal rounds
  still meet on the corner ball. Where two rounds there end at the far end of the third
  edge, they roll on round its round, and the executives make that corner or refuse it
  (`rolls_round_a_pick`): cut together, it would have a crease. If the cuts cannot be trimmed together, refuse
  with `BandsOverlap`.
  A blend whose edge ends at the wall of a round hole runs on to that wall, where every corner it
  has past the edge's end is on the wall (`PickEnd`). Where its bar would get past the hole to a part
  of the edge that was not picked, it stops at the edge's end and that part stays sharp; where
  that part is picked too, the two are one edge and the blend goes on past the hole (`past_holes`). Chamfers that take
  all that a boss on an end face stands on are refused (`Error::ChamferUnderBoss`, ops
  `stands_on_what_is_taken`); a boss with part of its foot left stays whole.
  Chamfers come here after any refusal of the executives but one of the picks, also where their
  own result was no closed solid.
  The executives come after these and can still build one of a strip's two rounds and drop the
  other pick, as with a boss on the strip or a pocket under the ball's contact. That is refused
  where the dropped edge's round would take more or one ball fits both (`leaves_sharp`).
  At a corner, a dropped edge whose own round would still take something gets it afterwards
  (`taken_whole::with_taken_edges`). Where that fails, or the result still holds
  material the edge's round takes (`runs_through`), and no round beside the edge runs past it
  (`rounds_end_within`), the blend is refused. An own round that does not build alone counts as failed.
  Tests: `blend_room.rs` `both_edges_of_a_strip_blended_wider_than_it_swallow_it`,
  `an_uneven_strip_is_rounded_as_the_corner_beyond_at_every_radius_past_it`,
  `a_strip_s_edges_rounded_at_two_radii_each_get_their_own_round`,
  `a_strip_with_an_opening_in_it_is_blended_round_the_opening`,
  `a_strip_s_edges_and_the_other_uprights_are_all_chamfered`,
  `a_strip_s_end_edges_are_chamfered_with_its_sides`,
  `a_closed_void_a_strip_s_blends_reach_is_opened`,
  `a_strip_with_something_beside_it_is_not_cut_through_that`,
  `a_strip_with_something_on_it_is_still_refused`,
  `a_strip_s_edges_that_end_at_a_side_hole_are_chamfered_to_its_wall`,
  `a_strip_s_edges_picked_above_a_side_hole_are_rounded_to_its_wall_and_not_below_it`,
  `a_strip_s_chamfer_wider_than_the_side_hole_it_ends_at_stops_at_the_edge_s_end`,
  `a_strip_s_edges_picked_on_both_sides_of_a_narrow_hole_are_chamfered_past_it`,
  `a_strip_s_chamfers_under_a_whole_boss_are_refused_and_say_so`,
  `both_edges_of_an_uneven_strip_are_rounded_and_with_a_boss_on_it_refused`,
  `a_strip_with_a_pocket_under_its_round_s_contact_is_refused_not_left_sharp`,
  `strips_side_by_side_are_blended_past_a_notch_in_an_outer_edge`,
  `strip_edges_at_different_heights_are_each_chamfered_over_their_own_length`,
  `three_uprights_in_a_row_are_chamfered_wider_than_the_faces_between_them`,
  `a_strip_s_edges_that_do_not_face_each_other_are_blended_each_to_its_own_ends`.
  A convex round refused where its bands swallow a small face bounded by picked edges (every
  vertex of the face ends a picked edge of it, two or more of its edges are picked, and its other
  edges are short, at most four sizes: a corner cut whose top and both uprights are rounded with
  the cube's top edges) is built as the blend of the part with that face taken out and its
  neighbours extended to meet (Delete Face's heal): the picked edges kept and the new edges
  between faces across picked edges of it are blended, and the result is taken only where it lies
  within the part as it was, so the heal's fill is all taken off again. It is not taken either where an edge
  nobody picked, in line with a picked one past an opening, went with it. An edge of the face picked
  besides, with no new edge that answers it (a strip's end edge), is gone with the face where the
  result keeps nothing its own round would take over its length; where some of that is left, the
  refusal stands. Every face is the kernel's own. A chamfer cuts back from each picked edge, not from where the neighbours would meet, so its
  refusal stands. (`blend::consume`, ops `blend::consume::blend_consuming_faces`.) Test: `blend_room.rs`
  `a_corner_of_rounds_swallows_a_small_cut_of_its_upright_edge`,
  `a_round_that_takes_a_flat_with_its_end_edges_is_the_round_of_the_wedge`.
  Two rounds that meet at a turn of a fraction of a degree, just where their common face bends (a
  flat top running on into a round), are tangent to it and to each other where their shared edge
  starts, and two curves of their intersection cross there. Where the intersector finds no curve
  through both ends of that edge, the edge is the line on one round between them, taken only where
  it is proved to lie on the other within the tolerance (`line_on_both_fillets`). Test:
  `blend_crossing.rs` `rounds_meet_at_a_slight_turn_where_the_top_bends_into_a_round`.
  The same line ends a blend on a side face it all but touches: a chamfer round a rim that meets an
  older chamfer of its own size, or of one a rounding error away. There a rail's end placed to the
  tolerance `t` can lie `sqrt(2 r t)` along the rim (`r` its radius) from the curve the intersector
  finds (`side_face_intersection`). Test: `blend_chamfer_corner.rs`
  `a_rim_chamfer_ends_on_an_older_chamfer_of_all_but_its_own_size`.
  Where the rounded edges meet G1 at a vertex of three edges and the side edge leaves the
  vertex along one of them (a chamfer's top edge running tangent into a cone's rim, the cone
  cutting into the chamfer), the face between that edge and the side edge closes to a point
  there. That round has no face to run on along past the vertex, while the other runs on over
  the side edge, so the mitre starts where the rails cross ahead of the vertex along the
  closing round's rail, not ahead along both (`rails_crossing`, `fillet_geom/p2.rs`).
  Where the shared face turns back at the vertex (a notch between the rounded edges: the face
  is all round the vertex but for the notch) the rails cross behind the vertex along both.
  Neither round ends at its edge's end: each runs on past it, over its other face continued,
  as far as the other's rail, and the mitre runs from that crossing to the side edge. Two
  equal chamfers `d` in a notch of angle `a` between planes cross `d / tan(a / 2)` behind
  the vertex. Faces that are not planes are continued along the edge as far as twice that
  distance, taken between the rails' tangent lines at the vertex
  (`tangent_lines_crossing_behind`: a face that ends there runs on along its tangent), not by
  a share of their own length, which says nothing of where the rails cross.
  Where four edges meet at the vertex, the two rounds' other faces do not meet in one side edge:
  an end face lies between them, bounded by the two side edges. The mitre is the same crease,
  from the rails' crossing on the shared face to where it meets the end face, and each round
  then ends on the end face along its end rib (S ∩ E, as an End), from that point to where its
  rail on its other face meets its side edge. The crease's far end is placed first, as the
  common point of the two rounds and the end face, solved where the three cross transversally
  (`blend_corner/end_face_mitre.rs`); it does not depend on a trace out of the rails' crossing,
  where the rounds touch. Between its two placed ends the crease is of the class its rounds
  give it at three edges where that construction can end on the end face: two cylinders of
  one radius whose axes meet, on a planar shared face, take the exact conic, where its end at
  the placed point's angle about the axis is within the corner's tolerance of that point, which
  is not moved (`exact_mitre_curve`); any other pair takes the rounds' intersection traced
  between the two ends, which starts at the touching point (the section-by-section mitre of
  `blend_corner/section_mitre.rs` ends on a side edge by construction and does not serve this
  corner yet, so the pairs it serves at three edges are traced here). It is the limit of the
  two mitres of three edges the vertex makes when the side edges are moved apart. It is built
  where the four edges are of one convexity and the common point found is inside the end face,
  inside both rounds and on the vertex's side of the rails' crossing. It is refused, naming
  which: where a round's rail on its other face crosses the other round, nearest the vertex,
  inside that face (the crease leaves that round short of the end face); where a rail's end is
  not found on its side edge's own span (no crossing found, or one past the edge's end or on
  the next edge between the same two faces); where a side edge is not of the rounds' convexity
  (of the other, or smooth); where the far end is not found, or the common point found is not
  inside the end face, not inside both rounds or not on the vertex's side of the rails'
  crossing (not found is said as not found, never as a size); and where the rails, taken to
  second order at the vertex, have no crossing on the shared face beside the vertex ahead of it
  along both edges. Of the last, rounded edges that run on into each other with different
  sections either side of the end face (an outline's edge below and above a pocket's floor)
  have rails side by side at every size and so no mitre; the result there is a step,
  each round ending on the end face as an End of its own. The end-face mitre's rail
  classifier recognises the event, and `blend_corner/step_ends.rs` plans the independent
  Ends, keeping other selected corners together. Ops builds each group on the original body: convex Ends remove
  material and their results are intersected; concave Ends add material and their results
  are united. The exact boolean trims both ribs and the intervening face, including where
  the ribs cross on that face. This construction also serves equal-distance chamfers.
  Mixed-convexity selections and selections in which other joint corners reconnect both
  sides of a step retain their existing joint construction or refusal.
  Two rounded edges in one line that share no face at the vertex, one convex and the other
  concave, have no joint corner. `blend/run_on.rs` puts them in turns, each blend ending at the
  vertex as it does alone.
  Rounded edges that leave the vertex along one tangent, within the blend's tangency tolerance
  (the shared face closes to a point there), have rails that run side by side or coincide at
  every size, and are refused saying so. Where the face that closes is flat and what closes it
  is the foot of a cylinder wall standing on it, a foot that ends on the rounded edge at both
  ends (a pocket's wall crossing a ledge's rim a few degrees off tangent), the application
  builds the step (`solidcore-ops/src/blend/round_into_wall.rs`): the round
  of the closing face on the part without the wall, the wall carried on through the face and
  the part within it given back, then the edges past the foot's ends, each ending there as an
  End of its own (cut square at the smooth vertex, or run on onto the wall where the End reads
  the edge the wall cut as turning towards the blend). Only the rounded edges of the closing
  face, with those they meet in corners, are rounded on the part without the wall, each such
  set as a round of its own; every other rounded edge is rounded with those past the foot's
  ends, since the part without the wall lacks the edges on the wall's side of the face and the
  wall given back takes back what a round took off an edge within it
  (`solidcore-blend` `round_into_wall::turns`). A size at which that step is not built
  (a round too large, or none left outside the wall of one built without it, whatever the
  others left) is refused as too large, not as a face no size fits; a step that fails with an
  error of its own (the check of the body built, say) gives that error. Only a wall standing
  outside its circle is carried on so (a cavity's: the rounded edges lie within the circle,
  and the part on the wall's side is cut away over the whole body); a wall standing within it
  (a post across the rim) is not planned, since the box cut away round its circle would cross
  the rounded edges and leave the round short of the wall. The same construction carries on
  an open run of planar walls with one leaning over the flat face (an overhang), each
  wall along its own slope as a half-space, and the two kinds of feet that close no loop meet
  in three places. The plan (`solidcore-blend` `round_into_wall::plan`) settles the feet of the
  walls ruled along the face's normal first: where each of their chains closes into a loop or
  is such a cylinder's foot, the loops and cylinders are planned, and the planes off square to
  the face beside them in their runs; where it does not, no loop or cylinder of that face is
  planned and the planes square to it join those runs, of which only a run with a leaning wall
  is planned, or, as a caller's last try (`BlendOptions::square_wall_runs`), a run of walls all
  square to the face that a straight rounded edge runs into at its end. A round refused as having no room on the flat face is built this way under one
  condition, a planned wall that leaves none at any size: one leaning over the face, or one
  whose foot ends on the rounded edge. And where the build with the columns of such feet gives
  nothing, the round is built with the columns of the faces whose feet all close into loops,
  alone, as before either kind was planned (not for a round refused as having no room, which
  was not built then); only where those give nothing too does a refusal stand, the kernel's
  beside a run of planes, too large beside a cylinder's foot. Beside a foot that closes into a
  loop (a post's), the part given back reaches three sizes into the face's material, through a
  thinner plate, so it would take back the round of an edge on the plate's far side under the
  post. Such edges, with those they meet in corners, are rounded after the wall is given back;
  where they meet the closing face's own rounded edges in corners, all are one round, and the
  part given back ends midway between the two rounds (`round_into_wall::end_short`).
  A column can hold a
  picked edge within it too (the next edge along, past a low step that leans), and the
  part given back there would undo its round. Where a sharp edge of the body built still runs
  along a picked edge, nothing is built: the round is refused as too large at that edge.
  Not so for the end of an edge that runs into a wall over an earlier round's foot: the round
  stops on that wall's plane, and the piece of the edge behind it keeps its corner.
  One such vertex is built in the
  kernel: two plane faces that only
  touch there, sharing no edge (a flat cut tangent to a cone's top rim), with two rounded edges
  on each, all four of one radius, convex, leaving the vertex along the planes' common line.
  The rounds are the opening of the body by the ball (convex edges, one radius), and the
  opening has a face the edges do not name: the cylinder the ball leaves rolling on the two
  planes alone, between the points where it comes to rest on a third face. Since
  (P ∩ Q)∘ = (P∘ ∩ Q)∘ for the opening ∘, where P is the two planes' wedge, that cylinder is
  cut first, as the round of the wedge's edge (the planes' common line, which the body reaches
  at the vertex only), and the chain is then rounded on what it left, with the cylinder's two
  end edges: each end is a Ball of three equal rounds. The plan is the kernel's
  (`blend/touching_faces.rs`); ops cuts and rounds. Where the cut does
  not leave the cylinder (the difference fails at an end of the cylinder, where it touches a
  plane on an edge of the body), the corner is refused, naming the vertex; the rounds are
  not built together there. A second such vertex is built: the side wall of a rounded edge
  has no height there, because a ridge joined in front of the wall just reaches the edge's
  other face (a ring whose lip touches the face it stands on). The wall is left as plane
  faces in one plane that only touch at the vertex, the edge is in two pieces that run on
  into each other there, and the ridge's two faces and its line make five edges. The round
  on each side has no wall at the vertex to roll on at any radius, so it ends there as it
  ends alone: on the ridge's face on its side, carried on behind the wall. The plan is the
  kernel's (`blend/pinched_wall.rs`); ops rounds the two sides in turns, in either order.
  Where neither order builds, a side refused alone as too large gives that refusal (of the
  two sides', the one naming the smaller size), else a side refused alone for want of room
  gives that one, which names no place; only where neither side is refused so is the corner
  refused as unsupported, naming the vertex. A third such corner is built: two rounds of one
  radius meet at a vertex with a sharp edge that is not rounded between their plane faces, and
  their other faces there are one smooth skin (a narrow round between a wall and a leaning
  side, held as one face or as several joined by smooth edges). The corner is at the ball that
  touches both planes and the skin. While that ball rests on a face at the vertex the corner
  is the mitre above. Past the radius at which its contact crosses a smooth edge of the skin
  that does not reach the vertex, each round has left the faces at the vertex before its end
  (an End past a smooth edge, above), and the pieces that cross are not the two that meet at
  the vertex. The rounds are then the body with each chain rounded alone, intersected:
  rounding is the opening of the body by the ball, built for sub-objects and combined by
  Boolean operations [53]; neither opening touches the edge between the planes, which stays
  sharp to where the rounds start; and the two rounds cut each other in their mitre, from the
  end face to the ball's contact with the skin. The plan is the kernel's
  (`blend/joint_corner.rs`: the ball's centre is a root on the line the two planes' offsets
  share, the skin walked outward a ring of faces at a time to the face that holds the
  contact; the ball is inside the body, so only edges that bound material are planned, and
  a sheet's rounds, whose edges bound none, are built as before); ops rounds each chain on a
  copy of the body and intersects the copies. The intersection keeps what a round takes off
  and would lose what a round adds, so nothing is planned for a request with an edge that is
  not convex, anywhere on the body: it is built as before. Chains that meet at a vertex
  without a planned corner have a corner of their own there and are rounded on one copy; a
  planned corner between two chains that also meet so is not planned
  (`turns_of` in `solidcore-ops/src/blend/joint_corner.rs`). Where a
  chain alone is refused naming a size, that is the refusal; a surface not certified in its
  certificate's work is refused as that; otherwise the corner is refused as too large, naming
  as its estimate the radius under which the ball rests on the vertex's own faces, and no
  bound, since the construction builds larger radii. Tests:
  `two_rounds_whose_corner_ball_rests_past_a_smooth_edge_cross_in_their_mitre` and its
  neighbours in `solidcore-ops/tests/tangent_rollover.rs`,
  `two_rounds_past_a_smooth_edge_asked_with_a_concave_edge_never_lose_its_round` there for a
  concave edge, and
  `two_rounds_meeting_at_a_sheet_s_corner_are_not_planned_and_build_as_before` for a
  sheet. Rails that cross only
  past the vertex along one edge, or behind it along both, are refused without being told
  apart.
  When two opposite edges in a four-edge Turn are rounded and their rails cross a side
  edge at different points, the round whose rail crosses farther from the corner runs
  on to the face across that edge. The other rail ends where it meets the continuing
  round on its own trimmed face. At a side edge classified as tangent by the corner's
  Join angle, the continuing round touches the face across the edge. The side cut is a
  tangent end (§3.1), built from the seam toward the split end. For the rail crossing,
  the two crossings' separation gives the initial step into the retained side of the
  seam. The mitre holds its two rail endpoints and uses the existing section solver
  between them. The fitted curve is accepted only when the trim gap is bounded along
  its whole length on both exact rounds.
  Inserting such a corner can place both ends of a short one-sided cut at the same
  point before stitching. When exactly one curve endpoint still matches that point,
  an upper bound on the curve's length plus its matching endpoint's gap and that
  endpoint's evaluation rounding encloses the cut in the existing vertex and edge zones. This permits squeezing the cut at the
  point chosen during imprinting. The regression is
  `a_round_along_a_chamfer_round_a_drafted_rounded_tray_builds` in the blend ops tests.
- **Swept.** Each round ends on its own section in the plane through the side edge square to its
  edge; the section is revolved about the side edge through the corner's turn. Between planes at a
  straight side edge this is an exact torus segment (a horn torus touching the axis at the side
  vertex), G1 to both rounds. It is the ball kept touching the side edge: the offset of an edge is a
  cylinder about it, so the spine there is a circle and the envelope a torus [37, 6, 18, 8]. The
  ball can circle the side edge only where its own side of the faces there is the wide one: a
  concave round's ball lies in the air, a convex round's in the material, and a sharp concave
  side edge leaves the air a narrow wedge, a convex one the material. So Swept builds where the
  side edge and the rounds differ in convexity (a boss base's concave rounds about its convex
  upright edge; an L's convex top rounds about its concave inner edge), and is refused where they
  agree (a pocket rim's concave rounds at its concave corner edge; a box's convex rounds at its
  convex corner edge), naming the corner radius that would let it pass (R ≥ r). Rounds of
  different convexity are not swept yet.
- **Ball.** The rounds end on the corner ball's sphere [37, 6]. Stereographic construction [8]
  makes rational patches of degree (4, 2) exactly on that sphere. For four or more spherical
  supports, the existing solver certifies the ball centre where the first three offsets meet.
  The centre's enclosure must lie within tolerance of every remaining offset sphere. The same
  construction closes the ring of contacts with triangular patches on the common sphere
  (`blend_corner/ball.rs`).
- **Chamfer.** Where every edge at the vertex is chamfered and every chamfer is a plane, the
  chamfer planes close the corner exactly. The Mitre runs each plane on until it meets the others:
  three meet at one point M (a 3x3 solve), pairwise along the exact lines from the rails' crossings
  X_i to M, with no corner face. The Facet cuts the corner off with the plane through the X_i; its
  edges are the chamfers' end sections. Validity is sign tests on linear forms at the part-scale
  rounding gate. A mitre point outside the corner is refused, naming the largest size of the
  too-wide chamfer that keeps it inside. Four or more chamfers build the facet where their
  crossings are coplanar (their mitre is refused, naming why); where they are not, the corner is a
  patch whichever type was asked: the chamfers stop at their crossings and n bilinear
  quadrilaterals round the crossings' centroid close the skew polygon of their end sections, G0
  to each other and to each chamfer (at four sides, the one bilinear patch of the crossings).
  Chamfer planes so nearly coplanar
  that the points where they meet are not determined to the part's rounding are refused, naming
  that. Three chamfers of both convexities between planes (an L block's inner corner with its
  two top edges, a pillar's foot with its upright edge: one face's angle at the vertex is reflex,
  the face between the two chamfers of one convexity) are mitred on the same three lines X_i-M.
  The pair's planes run on over the odd chamfer's wedge until they meet its plane, so M lies
  between the odd chamfer's rails and past the pair's rails on the odd chamfer's faces; the
  pair's surfaces are continued there, exactly, on their own parameters. The mitre line of the
  pair is a crease of the other convexity than its chamfers' edges, so each X_i is on the
  vertex's side of the third chamfer where the mitre holds. It holds where M is
  between the odd chamfer's rails and on the pair's side of the reflex face, and each X_i is on
  the vertex's side of the third chamfer: sign tests on the same linear forms. (For chamfers
  with one setback on both their faces, at right angles, that is while the pair's sizes differ
  by less than the odd chamfer's size.) Past that the too-wide chamfer is refused with its fit,
  asked a corner type or not; where the sizes that build are narrower than the fit margin, the
  refusal names the edge and no size. A Facet asked
  there is refused, naming the vertex. The corner keeps its definition: its chamfers and the points they meet in (opt-in, WR-716).
- **Chamfer Ends meeting across an edge.** Two chamfers on one face can end at the two
  vertices of an unchamfered edge of it, each an End on the face beyond that edge (a box's
  top edges after its upright edges were chamfered). Where their bands reach past each other
  across the edge, the End ribs cross and the chamfer planes meet the end face in a point no
  per-vertex End makes. A chamfer between planes keeps a half-space near the corner, and
  intersections commute, so such a selection is built in passes, no two picks of a pass
  meeting this way and picks that share a vertex in one pass: each End of a later pass is
  the single-edge End on an earlier pass's chamfer (`blend_corner/crossing_ends.rs`, #17026).
  Where picks sharing vertices link the two picks of a meeting (a box's four top edges after
  one upright edge was chamfered), the later of the two leaves them (the earlier, where the
  later runs straight on into another pick) and its corners with them are built in turns, the
  same solid; meetings that close an odd ring take a third pass. With the Facet asked, a pick
  ending at a corner whose every edge is picked never leaves (in turns that corner would be the
  mitre); the other pick of the meeting does, or with neither free the selection is not planned.
  Parallel or converging picks, whose bands overlap along their length, are not split.
- **A concave and a convex chamfer meeting across an earlier chamfer's flat.** The corner of one
  concave and two convex edges, one of the convex ones chamfered before (a step's foot and the
  floor's outer edge after the step's upright edge): the two picks end at the two vertices of the
  floor's edge along that flat, each an End on its plane. The concave chamfer's fill stops there,
  where the mitre of the three has it run on under the flat to the other chamfer. What is missing
  is the tetrahedron between the floor and the three flats, a 3x3 solve per corner. It is planned
  before the chamfers and joined on after them, only where the three flats meet strictly between
  the concave chamfer's rails and nothing else of the part comes near (`blend/fill_past_flat.rs`,
  #38112). An earlier flat too wide for that keeps both Ends as they are. Equal distances and the
  Mitre only.
- **A concave blend whose end face stops at a rising one.** The End of a round or chamfer lies on
  the end face E carried on as far as the rails need. Where E stops at an inside edge short of a
  rail and a flat face Q rises from there (an arm's top, level beside the corner and then sloping
  up), the fill ended on E's plane beside Q, an open ledge between them. What is missing is the
  blend's own section, along the edge, between E's plane and Q's: the section's prism within the
  wedge the two planes make. It is planned before the blends and joined on after them
  (`blend/fill_up_rise.rs`, #41953), only between flat faces, where three edges meet at both ends
  of E's edge with the wall, Q's own edge with the wall runs on past the rail, Q stands over E at
  that contact and not at the other, and nothing else of the part comes near. A top that falls
  away instead trims the fill without this. Constant radius or equal distances only.
- **A concave round's End on two flats.** An inside corner's edge whose walls' feet were chamfered
  ends on the two chamfers' flats, and its round leaves one wall onto one flat and the other wall
  onto the other. The End caps the round with one flat, extended, which rises towards the other
  wall and leaves the space between the two flats open there. Both flats run on under the round
  until they meet, so the End is the further of the two everywhere: what the one flat's cap lacks
  is the round's section kept between the two flats, on the side of the line they meet in where
  the other is the further one. With flats of different sizes the edge ends on one of them, and a
  short edge of the other's wall leads backwards to where their line starts; the open corner
  beside that short edge is taken in, so that the line runs on unbroken. Where the line reaches the
  first flat's wall only past the round's contact, the other flat is the End under the whole
  round, and that wall runs on down to it as far as the line. The piece is planned from the planes
  before the rounds and joined on after them, where its middle is open air and nothing of its
  faces against the walls and the cap is left over (`blend/fill_to_mitre.rs`). Two inside edges end
  to end at a corner in one pick (a funnel's sloping edge and its outlet's, #43921) are rounded in
  turns, and each turn does the same; a turn whose piece cannot be joined on is refused. Constant
  rounds of an edge between two planes only. A round is refused where a hole in a wall or a flat
  comes into the piece and what is missing of it lies against solid wall beside the hole; an
  opening that breaks out over a face's own outline, or takes all that is missing, keeps the End as
  it is, and so do flats whose line does not run up into the part (an end under an overhang,
  `a_blend_on_one_edge_under_an_overhanging_tapered_block_ends_on_the_faces_beyond`,
  `solidcore-ops/tests/blend.rs`).

- **A convex and a concave chamfer at a vertex of three edges, the third sharp.** Two of the
  three edges are of one convexity and the odd one of the other (an L block's inner top corner,
  or a pillar's foot); the odd edge is chamfered with one of the pair. The two chamfers meet in
  one point, X, where their rails cross on the face they share. The corner is the plane through
  X and the sharp edge's line: a triangle between X, the point where one chamfer's rail meets
  the sharp edge, and the point where the other's meets its continuation past the vertex. These
  are the rails' crossings of three chamfers as the third's size goes to 0, so it is the Facet's
  limit. Neither chamfer runs on over the other, so the order of the picks does not matter and
  two such corners on one short edge do not meet before its chamfers do. The topology is the 3x2
  mixed corner's, which rounds have there too (`fillet_corner/topology/mixed_3x2.rs`)
  (SolidCraft #23136). The plane holds the sharp edge only where that edge is a line, whatever
  its faces are (`a_concave_arc_and_a_convex_line_are_chamfered_together_across_a_plane` in
  `solidcore-ops/tests/blend_chamfer_corner.rs`). Where it is a curve (an arc where a step
  meets a cylinder wall), the corner is the cone from X over that curve, from the point on its
  continuation to the point on it (`create_cone_over_curve`): the sharp edge keeps its place,
  each line from X to the curve's ends runs along a chamfer, and over a line the cone is that
  plane (`a_mixed_chamfer_corner_whose_sharp_edge_is_an_arc_is_closed_by_a_cone` there). The
  edge is a line by its whole curve, not by samples, which a narrow bend between them passes.
- **A seam that cuts a short piece off the chain.** A seam is the surface's parameterisation,
  not a feature, and two pieces of a chain joined at a seam's vertex are blended as two
  solvers joined there. Where the seam of a closed face (a closed B-spline face or an
  extrusion of a closed B-spline curve, a cone or cylinder, a torus) cuts off a piece of the
  chain no longer than the blend reaches (a notch cut just past the seam of an extruded spline
  outline, or of a cone's or a half torus's rim, leaves a sliver of the rim between them), that
  piece's blend cannot hold the corner at its other end: the corner's mitre lies past the seam,
  on the next piece's blend, or the piece's rails are within the part's resolution. Before the
  session, the face's seam is moved into the middle of the widest gap the chain leaves on it
  (`blend/seam_pieces.rs`; a spline surface split and joined the other way round at that
  isoline, `surface/spline_seam.rs`; a cone or a torus turned about its axis,
  `surface/step_seam.rs`), the pieces are one edge again, and the seam is not put back. Where
  the face crosses its seam and is split there into two faces on one cone or cylinder (a
  boss whose seam lies just short of a pocket's side wall, leaving a short piece of the
  pocket floor's edge along it), the two faces are given their surface turned into the
  widest gap they leave round the axis and joined across the split, as the shell joins them
  (`topology/brep/seam_turn.rs`, `offset/shell_seams.rs`). A piece longer than the blend is
  joined too where it lies within the reach of the chain's corner at its other end: two chain
  edges meeting at an angle a under a right angle put the ball against both walls r cot(a / 2)
  along each, and a seam inside that reach has the corner's blend run on past it (the boss's
  floor edge meets the pocket wall's at 48.19 degrees, 2.236 r; SolidCraft #30374). Where the
  seam of a cone or cylinder only touches the chain at a vertex, running on through it (a
  hole's opening a hair off a cylinder's seam, which the cut leaves touching it within
  tolerance), the seam's two
  edges lie between the two pieces' blends at the Join whatever the size: the seam is moved off
  the chain whatever the pieces' length (`seam_pieces::seam_touch`; solidcore-ops'
  `tests/blend_seam_band.rs`). Pieces asked at different sizes,
  or chamfered along different sides, stay apart: joined, they are one edge, which takes one
  size and runs along one face. A face's seam is turned whole, which joins the pieces at every
  vertex it ended at, so a face with such a pair at any of its seam's vertices is not turned. The
  chamfers (`chamfer_sides`, and `blend`'s equal chamfer) and the rounds (`blend`, on a copy:
  a turn that fails leaves the body as it was) take it
  (`fillets/19691-chamfer-notch-beside-a-spline-s-seam-0-4-by-0-2`,
  `fillets/23648-cone-rim-notched-beside-its-seam-r0-1`, and #19689's half torus in
  solidcore-ops' `tests/blend.rs`).
- **Setback** [44, 43]. Each blend stops at a setback distance from the vertex. The hole has 2n
  sides: n profile curves (the blends' end sections) alternating with n spring curves on the faces.
  Plain trimlines that simply meet give poor shapes for unequal radii, edges far from 90° and
  convex–concave mixes [44]. The fill:
  - follows the setback split: one setback patch per blend plus an n-sided interior region. The
    central split of the 2n-sided hole has a twist incompatibility for 2n = 6, 8, 10; the setback
    split does not [44];
  - takes its boundary rows exactly from the rounds' end jets; each setback patch meets the
    interior through a connecting map, which is Gᵏ exactly [13];
  - makes the interior one polynomial map of a regular n-gon, so its parts meet each other as one
    surface and there is no vertex-enclosure condition at the centre [47, 12];
  - is chosen as the least thin-plate energy among the fills that meet every condition exactly, and
    certified convex: at a convex corner the fill stays inside the rounds' prisms with K ≥ 0
    (mirrored at concave corners). Convexity is required because rounding a convex body with
    constant balls is an opening by a ball, which keeps it convex;
  - uses no least squares and no averaging.

  The default setback is the larger of 1.5 r and the contact-line minimum plus 0.25 r. Where that
  does not certify, the automatic setback grows to the smallest common scale that certifies, up to 2×.
  That scale is found by bisecting in steps of a thousandth, within a fixed budget of attempts, and
  the search assumes certification is monotone in scale (every scale above one that certifies
  certifies too). That assumption is checked on a grid of cases, not proved; replacing the budgeted
  search with a proved rule is open work. A setback the user gives explicitly that
  does not fit or does not certify is refused, naming the size that does. Beside a curved
  face each spring curve must also stay inside its trimmed face, kept clear of the face's
  other edges on the control points of both. A setback that takes one off is refused,
  naming the largest common scale that keeps every one on (where none at or above the
  rails' crossing does, no setback builds): found by the same bisection, then halved in its
  last thousandth down to the corner's tolerance. That search assumes
  a spring curve on its face stays on it at every smaller setback; this too is checked on
  cases, not proved. The size it names is always one the check itself found clear, so a
  failure of the assumption can only make it smaller than need be. Where the growth
  certifies no setback, or only one that does not fit on its edges, or no setback keeps the
  springs on, the refusal carries the corner's vertex and the test that failed, and names no
  size (`BlendRefusal::SetbackUncertified`); where a far corner's cut of a rail held the
  growth, it names that reach instead (`BlendRefusal::SetbackUncertifiedWithinRails`). Where
  a rail's reach held the growth and a spring curve or a corner's piece did too, the refusal is
  the one that the spring or the piece gives (the fill's cause where no spring curve can be
  made), and names no size. No uncertified fill is ever returned.

  **Mixed convexity** (convex and concave edges at one vertex, every edge rounded with the
  curvature section between planes): the same 2n-sided hole and the same order-2 fill, with a
  finite spring curve on every face, the faces between a convex and a concave round included
  (owner, 2026-11-13). Each round removes a strip of each of its faces whatever its convexity,
  so the concave and convex ends never touch and the spring keeps them apart. The fill is a
  saddle there and cannot be certified convex; it carries the certificate any convexity mix
  has instead:
  - its normal is regular and to the material's side: on every patch `N . d` is certified one
    sign, away from zero, by interval enclosure of its Bernstein form, d the outward normal of
    the patch's round (an interior part: the corner's, the faces' outward normals summed), one
    sign over the whole fill. This certificate replaces a sampled fold check for every order-2
    fill;
  - it stays off the faces' kept parts. A face between two rounds of one convexity keeps the
    half-space test above. A face between a convex and a concave round has no side the fill
    keeps to: at a convex edge meeting concave ones the fill dips under the faces' planes
    regardless of representation [44], inside the rounds' strips. There every piece of the fill is
    certified one of three ways: beside a spring half, its projected cross derivative points
    into the hole; elsewhere, its projection lies on the vertex's side of the rails bounding the
    kept part (both rails where the face's angle at the vertex is reflex); at the base point, on
    the hole's side of the spring's tangent. A piece certified none of these ways after the
    fixed number of halvings refuses the corner.

  A mixed corner whose fill is G1 (no saddle certifies convex), or which lies beside a curved
  face (its kept parts have no test yet), is not set back.

**Corners in a radius law.** A law with a corner (r continuous, r′ not) is a corner of the union of
balls. At a dip the corner ball's sphere zone between the two sides' touch circles lies on the
round, G1 to both sides; it is built as an exact rational biquadratic patch. At a peak the two
sides' envelopes cross and each ends on the crossing curve, a crease.

### 3.3 Folds and room: the checks

The checks are Lukács's, stated exactly [29, 30]:
1. **Each face locally encloses the ball.** At every contact, h_i(r) = (E − rL)(G − rN) − (F − rM)² > 0,
   with (E, F, G) and (L, M, N) the face's fundamental forms. h_i = 0 means r is a principal radius
   of curvature there (a focal point) and the offset degenerates.
2. **No local self-intersection.** Every point of the section arc is progressive (f_tt > 0), Lukács's
   condition (4.28).
3. **Variable rounds use the envelope**, never the great-circle sweep (§2.2).

A transversality check (spine against the Voronoi surface) was built and then shown redundant with
the station solve: it can fire only where the two offsets are tangent, where the solve already finds
no section. It was deleted.

A blend past a check is refused, naming the radius where the check first fails. It is never built
folded and never trimmed back.

### 3.4 Overflow: trimmed at the crease, in place

Where a rail reaches the rim of its face (a cliff), the blend is kept and the sharp edge moves: the
blend is built on its faces continued past the rim and trimmed along its crease with the face beyond,
S ∩ X. For a plane X the crease is exact (a line on a cylinder, a conic on a cone); otherwise it is
certified. This replaces building a blend and subtracting the overflow afterwards.

![Cross-section of a round whose rail would land past a narrow top face, trimmed where it meets the cliff wall.](generic-blend/overflow-crease.svg)

*Figure 7. Keep the blend: the round keeps its radius and is trimmed in place at its crease with the
continued cliff face, so the rim moves down.*

A variable round whose radius law has corners (§3.2) is built from its exact sides, with their
crossing at a peak and the ball's zone at a dip, before it is trimmed: a crease may cross a corner.
Test: `blend.rs` `a_variable_round_with_a_corner_in_its_law_runs_over_a_hole`.

An overflowing blend can end on more than one face, where two chamfers meet in a mitre: there the End
has no end rib. The blend then runs on past that End, its rails not trimmed there, and the same crease
trim cuts it on each end face it meets. Two blends that reach each other past such Ends, where no
corner joins them, are refused: what lies under both would be taken off twice. So is such an overflow
beside a blend cut square where its edge bends within the tangency tolerance: it leaves a
sliver past the bend, which equal chamfers cut as their half-spaces take off. Tests:
`round_over_a_cliff_beside_a_mitred_end.rs`.

Where the round reaches over a boss that stands on the end face across the wall's edge, the boss's
opening splits that edge in two and the rail ends in the gap: the strip of the boss's top laid bare
is closed along the edge's line to the piece whose loop lies in the material (#36045). A round past
the boss's far side is still refused. Test: `blend_room.rs`
`a_round_reaching_over_a_boss_across_the_front_edge_builds`.

For a concave round whose rail leaves its face over a sharp convex far edge, the default is edge
contact: the ball rolls on that edge and the spine continues as the other offset meeting its pipe.
The round keeps its radius and the edge stays sharp. Test: `tangent_rollover.rs`
`a_round_wider_than_a_step_rolls_on_the_step_s_sharp_rim`. On an open edge the round ends on its
end faces: the rail ends where the edge it rolls on ends on the end face, at the side edge's far
end (#24374). Tests: `tangent_rollover.rs` `a_round_wider_than_a_strip_rolls_on_the_strip_s_sharp_rim`,
`wr696_fit_sizes.rs` `a_concave_round_past_a_wall_rolls_on_its_top_edge_and_ends_on_the_end_faces`.
Where the rail of a constant round of circular section leaves its face only partway, between
the edge's ends, and comes back onto it across the same sharp edge, convex where the rail
crosses it, whose face beyond carries on as no plane, cylinder or cone (so no wall carried on
trims the round, the crease trim of this section), the ball can ride that edge between the two
crossings. A round rides only where its caller asks for it (`EdgeOverflow::RideEdges`,
`FilletSession::set_ride_edges`), and is refused otherwise with the ride left out noted
(`edge_rides_left`): SolidCraft asks once every other way of building the round was refused, so a
round that builds without it keeps its result. The run's piece of the round has the
edge's pipe as its support on that side, the pieces before and after keep the face, and the rail
meets the edge where the ball touches both (`fillet_solver/p5/edge_ride.rs`). There the contact
lies on the bound of the faces' fan, so the pipe runs past each bound by a quarter of what the fan
lacks to a half turn (`FanReach::PastNormals`), and the piece's end is solved inside its support.
After the trace nine balls spread over the piece are checked against the closed
fan of the two faces' normals where it touches the edge, its centre within the fit of the fan's
bounding planes (at a crossing it lies in one: the ball touches the face too); a ride that does
not hold, or does not build, is refused as the run was before. Tests: `tangent_rollover.rs`
`a_round_past_a_dipping_arch_partway_rolls_on_its_edge_there`,
`a_round_rolls_partway_on_an_arch_that_dips_just_under_its_rail`.
The ride can also end where the round does. Where the face beside a concave round closes to a
point V at the end of the round's edge E₀, its other edge E there sharp, convex and tangent to E₀,
no ball rests on the face near V at any radius, but one that rides E fits up to V: the offset of the
round's other face W and E's pipe meet at V + r n_W, tangent to each other there, so both contacts
are V, the section shrinks to nothing and the round runs out in the point (§3.1). In the distance s
from V, with κ the relative curvature of E and E₀ in the face, the ball's centre rises over the
face by √(rκ) s to first order: the round's contact on W leaves V at that slope. The ride starts at
the one ball that touches the face, E and W at once, found on E as the zero of the clearance from W
of the ball resting on the face at E. The round's edge is split at that ball's section, a vertex and
no geometry; the piece before rolls on the face, the piece after on E's pipe, and they share the
section, a Join (`blend::ride_to_point`). A round rides so only where its caller asks, as above: a
wall beyond E that carries on above the face ends the round itself, and keeps doing so. Test:
`tangent_rollover.rs` `the_reported_cylinder_s_foot_is_rounded_to_both_its_points`.
A face may have several sharp edges the ball can lie on: beside a slot, the slot's near side, its end and
its far side. The first in the face's edge order is taken whose contact no other of them lies before, in
the round's own sections (`reaches_over_an_edge`); where one does for every edge, the first. Test: `blend.rs`
`a_foot_round_beside_a_slot_ends_on_the_slots_near_side`. Past the blended edge's ends, the probe for a rail
back on its face stays on each face's own domain: an extension of a face that ends at the edge is not that
face. Test: `tangent_rollover.rs` `a_boss_foot_round_beside_a_slot_in_a_taller_block_rests_on_the_slot_s_rim`.
A pocket past its walls is still refused (`blend.rs`). Convex overflow still moves the sharp edge.
The ball may touch the rim as little as the angle tolerance (0.5 degrees) past the face, along a
straight step, on a flat ledge about a coaxial wall, a boss's foot on a disc (#22150), and along
each edge of a chain, so a wall's foot rolls on the ledge's rim round a corner too
(#41649). Tests: `tangent_rollover.rs`
`a_boss_foot_round_wider_than_its_ledge_rolls_on_the_disc_s_rim`,
`a_foot_round_wider_than_its_ledge_rolls_on_the_rim_round_a_corner`.
That margin holds unless the other side's contact lies off its own face at every section too: then
that side rolls as well, and its roll can take the ball back off the edge. A post's foot round on a
ledge whose rim is rounded hangs a hair past the post's top beside the flat, but rolled onto the
rim's round it touches the post below its top. There the margin is the tangency tolerance, as it
was, but on a flat ledge about a coaxial wall: a post's foot round too large for its ledge rolls on
the ledge's sharp rim and is refused naming the size the post's top allows. Tests:
`a_post_s_foot_round_a_hair_past_its_top_rolls_onto_the_ledge_s_rounded_rim`,
`a_post_s_foot_round_too_large_for_its_ledge_names_the_size_the_post_s_top_allows`.
Nor does it hold where the sharp edge has a vertex of the round's own edge: the face between the two
runs out to nothing there, as a plate's slope does where its top meets a bar's round top. There too
the margin is the tangency tolerance (#43614). Test:
`a_foot_round_on_a_slope_that_thins_out_stays_on_the_slope`.
Where the ball so rolls onto two edges, a post's top edge and its ledge's rim, and the two together
do not hold, the edge is let go beside whose face the ball, resting on the other edge, is back on that
face (it touches the post below its top), and it rolls on the other alone. Test: `a_foot_round_larger_than_its_post_is_high_rests_on_a_narrow_ledge_s_rim`.
A concave round as wide as its floor along a straight wall touches the floor's rim there, and past
the wall's end, along an arc, it runs over that rim: its rail is nowhere on the floor, and the wall
beyond the rim it touches trims it (#41681). Test: `tangent_rollover.rs`
`a_foot_round_as_wide_as_its_floor_is_cut_off_by_the_front_along_the_wall_s_arcs`.
Where the ball also rolls past the boss's wall onto the round of its top, and so comes back over the
ledge, it rests on the ledge and the wall's side rolls alone. Test: `tangent_rollover.rs`
`a_boss_foot_round_that_touches_the_top_s_round_rests_on_its_ledge`.

A convex round bigger than the wall it rolls on keeps the wall's far edge: the default for new
fillets, per the owner (2026-12-10, #2541, #30466). It is a per-fillet choice, the blend's
`EdgeOverflow` (`FilletSession::set_keep_edges`): `KeepEdges`, the default, or `RollPast`, the crease
trim above, which a design saved before the choice keeps (SolidCraft's Fillet `overflow`). This applies where the
round on the continued wall would pass inside the wall's far rim, cutting into the material beyond
the face it leaves and swallowing that edge. The ball then touches the rim and stays tangent to the
face it keeps, so the round ends on the body's outline and the edge stays where it is. It rolls on
the surface tangent to it along the rim: the wall's plane turned about the rim, or its cylinder
leaned into a cone. Along a
straight edge the round is still an exact cylinder of the asked radius, its axis `r` from the kept
face and `r` from the rim.

This is built for a lone round along a straight edge between planes, or along a circular edge
between a plane square to its axis and a coaxial cylinder, whose ends are cut by planes
(`crate::blend::fillet_outline`). A round that passes the rim within the tolerance, or whose rail
stays on its wall, a round wider than both its faces (no ball tangent to one face and through
the other's rim), and every other configuration (a round of several, curved end faces) is trimmed
at its crease as above. Tests: `round_past_its_wall_on_the_continued_wall.rs`. A lone round between
such faces that was asked to keep the edges and moves one all the same, curved end faces included,
is counted (`solidcore_ops::rounds_rolled_past`), so that a caller can say so. Test: `blend.rs`
`rounds_rolled_past_counts_a_round_wider_than_both_its_faces`.

A round or chamfer of a whole circular rim between a plane square to its axis and a coaxial
cylinder, wider than one of the two faces whose far side is a concave coaxial circle (a short
boss's top rim, a shallow counterbore's rim), is the straight edge's case in the rim's half plane:
its section past the narrow side, kept at the far circle or rolled past it and trimmed by the
floor, turned a whole turn about the axis and cut from the part (`blend::rim_run_out`). Every
face is a turn of the section's pieces (a torus, a cone, the floor), so the result is exact. Test:
`blend_room.rs` `a_rim_blended_wider_than_a_short_face_beside_it_keeps_or_rolls_past_its_far_edge`.

A convex round wider than a face beside its edge can also run into the wall or floor past that face's
concave far edge. Rolled past, it is the round on the faces carried on, trimmed at its crease with the
wall's plane, so it takes the whole narrow face and ends on the wall (solidcraft#22150):

- **A boss's top.** A round boss sticks out of a flat wall by less than the radius, and the arc round
  its flat top is rounded. The ball's contact circle on the top's plane, `rho - r` about the axis, lies
  wholly behind the wall. The round's section is turned about the axis, as a whole rim's is, and cut
  off by the wall's plane (`blend::run_out::plan_past_narrow_side`, `RunOut::wall`). The boss's side must hold the ball's other contact, and
  `r < rho`. Kept edges are not built here. Test: `blend_room.rs`
  `an_arc_round_wider_than_the_face_beside_it_takes_a_boss_top_and_ends_on_the_wall`.
- **A bore's wall above its floor.** The rim of a slot or groove in a bore is rounded wider than the
  strip of the bore down to its flat floor. The bore is carried on below the floor, the round built
  there, and the body's material below the floor given back (`blend::round_into_wall::plan_bores`,
  `WallColumn::bore`), tried after the walls on flat faces, whether or not one was planned. Every
  other picked edge is rounded after that (`blend::round_into_wall::turns`): the material given back
  reaches past the round and would undo a round on the part's outside. Tests: `blend_room.rs`
  `a_bore_round_wider_than_the_face_beside_it_ends_on_the_bore_floor`,
  `a_bore_round_past_its_floor_keeps_the_round_of_the_cup_s_outer_edge`.

What stands on a face within the band of such a blend (a pin on the low step's top) keeps the
material under it, so that it does not come loose: its sides run on to the blend's face
(`blend.rs` `leaving_what_stands`, in solidcore-ops). A pin whose flat and round sides all run one
way that leans is carried on along that way (`blend::run_out::leaning_columns`), as far as the first
place it comes out of what the blend takes. One that this leaves loose, or whose sides do not run
one way (a tapered pin), stands on a column square to the face instead. Tests: `blend_room.rs`
`what_stands_on_a_low_step_within_a_wide_blend_stays_joined`,
`what_leans_on_a_low_step_within_a_wide_blend_goes_on_along_its_lean`.

A convex round along a straight edge between planes can end on a plane that no single face covers:
under a slab that stands on part of a block's top, the slab's underside covers one part of the end
and the block's top the other, in the same plane and facing the other way. Where the executives,
which end a round on one face, refuse it, the round takes off the part's material within its section
between the planes at its edge's ends (`blend::run_out::plan_to_square_ends`). Every face at the
ends is square to the edge, and nothing else of the part meets the round's band. Test:
`blend_room.rs` `a_round_ends_partly_under_a_slab_and_partly_on_the_top_beside_it`.

An equal chamfer whose plane breaks through a wall into the open air behind it (the corner of a
rim on a plate, chamfered past the rim's inner corner) is cut in the same way, after everything
else refused it (`blend::run_out::plan_chamfer_through_walls`): its face is left on the walls it
cuts. It is refused still where the part would fall in two, and where something stands in the
hollow within the chamfer (`ends_once_from_the_edge`). A round there is refused. Tests:
`blend_hollow.rs` `a_chamfer_past_a_rims_inner_corner_leaves_two_walls`,
`a_rim_that_would_fall_in_two_keeps_its_corner`,
`a_post_behind_the_rims_corner_is_not_cut_away_with_it`.

An equal chamfer of a concave edge between flat faces, one of which goes on past the edge's end (a
tab under a wall, flush with it), whose contact line reaches the face's far edge or lies beside the
tab, is filled between the planes square to the edge's ends after the executives refused it
(`blend::run_out::plan_chamfer_fill_to_square_ends`): the prism between its plane and the edge,
joined to the part, what goes on past an end left as it was. Its band must lie whole on both faces,
nothing may stand in the prism, and a wall across an end must hold the whole of the chamfer's end.
A tab that begins at the edge itself is refused. Test: `blend_chamfer_corner.rs`
`a_chamfer_as_wide_as_its_wall_ends_beside_a_tab_that_carries_the_wall_on`.

Equal chamfers that meet at a corner between flat faces, one of them wider than a face beside its
edge, are cut as their flats too, the narrow face swallowed: the line `d` from the edge lies on that
face's plane past its far edge, and the chamfer's plane crosses the next face instead, the same one
all along the edge (`blend::run_out::plan_chamfer_cut_past_sides`). Every edge its prism touches
must be convex. Where the next face turns by less than the tangency tolerance (10 degrees) this is
built before the executives, which take such an edge for smooth and roll the chamfer over it as a
round, to another flat than the one asked for; past a sharper turn, short of a right angle, it is
built after they refused (past a square one, a plate chamfered by more than its thickness, it stays
refused). A chamfer alone is not built this way. Test: `blend_chamfer_corner.rs`
`a_chamfer_wider_than_the_side_beside_it_is_mitred_with_a_top_edge_s`.

A lone convex chamfer wider than a face beside its edge whose far edge is concave (a low step's
top edge), asked to keep edges (`EdgeOverflow::KeepEdges`), keeps that far edge: it runs from its
distance on the wider face to the far edge, the triangle of the edge, that contact and the far
edge taken off, and the narrow face is swallowed (`blend::run_out::plan_past_narrow_side`). Rolled
past (the default of saved designs and of chamfers SolidCraft makes), it is built as below. Test:
`blend_room.rs` `a_chamfer_wider_than_a_low_step_keeps_its_foot_or_keeps_main_s_shelf_rolled_past`.

A convex chamfer whose rail runs off its face into the body's material, past the top edge of a wall
that hangs from the face, is built as if the face went on: the face is continued along its plane
under the chamfer, and the chamfer takes exactly what lies in the body. The wall keeps its top as a
flat at the face's height, a shelf. This holds too where the rail leaves the face past an end of the
chamfered edge, at an end where the face's side edge is concave: a window whose inner corners are
filled, so that its ceiling stops short of its sides. The end there is left open and cut by
the plane of the face that ends the chamfer. A round is refused there, naming the radius at which its
rail reaches the hanging wall: its face would meet the shelf tangentially. Within about a thousandth
of a millimetre past that size the shelf is smaller than the tolerance it is sewn to, and the chamfer
is refused naming the same size. A chamfer whose rail leaves the face past its far edge, out of the
body, at such an end is refused naming a size that stays on the face. Tests: `tangent_rollover.rs`
`a_window_chamfer_past_its_filled_corners_builds_as_if_the_ceiling_went_on`,
`a_tube_window_chamfer_past_its_slivers_builds_as_if_the_ceiling_went_on`.

A cylindrical or conical wall the blend ends on is continued the same way, along its axis: a round
ending on a notch shallower than its radius follows the notch's round wall below the notch's floor. A
cone is continued as deep as the blend's corners lie, not only to their feet on it, which lie nearer its
wide end; a cone that closes to its apex before that depth is continued to the feet only. The wall is one at the blended edge's end, and the blend must cross it from one of its faces to the other: a
blend wider than the notch comes back to the face it left, and is not ended on the wall this way. Nor is
any end of a blend that would run on past such a notch, along an edge nobody picked: it ends flat at both.
Tests: `blend_room.rs` `a_blend_ending_on_a_notch_s_round_wall_follows_it_below_the_notch_s_floor`,
`a_blend_ending_on_a_conical_notch_follows_it_below_the_notch_s_floor`,
`a_blend_beside_a_notch_narrower_than_itself_does_not_run_on_past_it`.

A fixed-offset concave round whose rail runs into an adjoining concave wall is trimmed at its crease with
that wall by the same construction. Every off-face run's exit and return must cross classified
manifold edges locally concave at those parameters; whole-edge samples cannot establish this
when a spline seam changes convexity. The end sections must fit their end faces. A run wrapping past both
end labels is eligible only on a topologically closed edge, where those labels refer to the
periodic seam rather than physical ends. The original round is cut on the
adjoining wall; it is not retraced as a tangent rollover. At a fixed-offset rail crossing, support tangency
requires the Join section-gap bound `2 o tan(a/2)` to be below the body's intersection tolerance,
where `o` is the solver's largest absolute support offset and `a` the tangent-plane angle. The
angular budget is also capped by the solver's angle tolerance.

Such a wall that goes right round its axis is continued past every corner of the blend, not only those at
the notch: where the axis leans along the edge, those can all lie higher on it than the blend's foot. Of a
wall that is part of a turn only the corners at that end count, since the far ones can make it grow round
its axis. Test: `blend_room.rs` `a_blend_ends_at_the_wall_of_a_shallow_notch_that_leans_along_its_edge`.

For concave overflow the added material ends flush with the continued cliff face, keeping the
original cliff edge, the default of T-FLEX on Parasolid [52]. A concave chamfer can touch a sharp
rim tangentially where its planar support ends. Its strips share their section on the continued
support. Where a rail crosses that rim into free space, the continued wall cuts the strip at the
crease. Where the rim bounds a slot or pocket with straight rims and flat walls, one of them leaning, all
its walls are continued and cut the strip together, so its ends lie on the leaning ones too (`blend.rs`
`a_foot_round_over_a_slot_ends_on_its_leaning_sides`). The crease and the crossed rim edges bound the extension of the wall. A closed strip
is divided at an interior section before cutting it at the tangent rim, so the two creases
keep their separate parameters at the seam. The pieces are sewn together on the same surface.
The Roll-over's second pass (§3.2) also trims its added material at the crease.
A concave chamfer at least as wide as the face it runs along (the floor) leaves that face
everywhere. When every other edge of the floor is a rim (not concave) to one wall, each wall,
curved or flat, is continued to trim the chamfer; the floor itself is consumed. At an end
corner where the far rail runs over such a rim, the end is built as a corner of mixed convexity.
Where a continued curved end face cuts the strip into more than two pieces, the one piece
holding the end's section is kept. A chamfer a hair narrower than the floor, leaving a sliver
of floor narrower than the tolerance, is built the same way: the sliver is consumed and the
chamfer's edge on the continued wall is split at the sliver's two ends. Test: `blend_room.rs`
`a_concave_chamfer_as_wide_as_its_floor_ends_flush_with_the_outer_wall`.
Other concave hanging-cliff overflows, rounds among them, remain refused. Convex overflow still moves the sharp edge.

A concave chamfer, which adds material, rolled over a convex crease between flat faces that the
solver's tangency tolerance lets a round roll over, keeps its own flat. That flat runs through its
two contacts on its own faces, the narrow one carried on past its far edge, and on until it meets
the face beyond, which bends into the material a little way past the crease. A ball rolled onto
that face keeps its offset from it, and its section there is another flat, set back less along
the other face. So the chamfer is rolled onto the face beyond with the two offsets whose feet are
where its flat meets the faces it runs on
(`fillet_tangent_rollover::carried_flat_offsets`), on both sides where both faces beside the edge
are narrower than it. With no crease this is the plain chamfer, and it changes continuously with
the crease's turn. Where the flat meets the plane of the face beyond before the crease (in a corner
near a straight angle), it is built as before. Test: `blend_room.rs`
`an_added_chamfer_wider_than_a_short_side_keeps_its_flat_past_a_slight_crease`.

A chamfer longer than a short round face beside its edge keeps its flat by the same rule, on an
outside and an inside edge, where that face runs smoothly into a cylinder or a plane. Each foot is
where it was asked for, on its own face carried on, and the flat runs on to the face beyond
(`fillet_tangent_rollover::flat_past_round_sides`). From a certain size on, the foot on the other
face lies past the centre of the short face, and no offsets from the two faces hold the chamfer; the
offsets of a straight section, which it is sized by there, are never rolled onto the face beyond. Where
the flat isn't proved to end on that face, such a chamfer is refused as too large. Tests:
`tangent_rollover.rs` `round_consumes_small_arc`.

A round on the two parallel concave edges of a flat strip between flat faces (the floor of a V
groove), so large that the ball touching both sides clears the strip, uses the strip up: it is
the round of the part with the strip taken out and the sides extended to meet behind it, where
the contact lines are on the sides, nothing comes into a side between its floor edge and its
contact line (a hole, a boss, a slot, another edge), the end faces are flat and square to the
edges, and the result holds the whole of the part (`blend::consume`, solidcraft#22150). A round
too large for such a groove that would cover a hole or a boss is refused naming it.

### 3.5 Refusals name the size that fits

![Left: offsets of a concave face collapse at its curvature radius. Right: a ball in a slot fits up to half the width.](generic-blend/refusal-size.svg)

*Figure 8. Two refusal causes. Fold: the offset collapses at the face's curvature radius. Room: the
ball must fit between the faces.*

Every refusal (no room, fold, too large, overflow that cannot be trimmed, a setback that does not fit)
returns the largest size that builds, computed from the cause's own geometry: in closed form where
one exists, else by solving that cause's geometry, never by building again. Where the cause's bound is
open (a size at it would leave a face or an edge of no extent), it is the bound less a thousand of the
edge's tolerances. The fillet session returns it next to the reason: `fit_size()` gives a `FitSize`, the size and
its `FitKind` (a radius, a setback or a setback scale; `blend::fillet_executive`).

Each cause is decided from its own geometry, before the construction that it would make fail
(#2401):
- **A recess's rim beside a narrow strip.** No corner is built between a round that rolls past the
  flat face beside its edge and the next round. On the rim of a convex recess with flat walls
  square to that face, none is needed: the material round the recess is the union of what lies
  behind each wall's plane, and a ball in it touches one wall at most, so the rounded part is the
  union of the sides, each with its own edge rounded. The kernel plans it
  (`solidcore-blend/src/blend/recess_rim.rs`): a ring round the rim and a block along each edge.
  Ops rounds each edge alone in its block, and takes from the part what the ring has and no block
  keeps (`solidcore-ops/src/blend/recess_rim.rs`). It is tried where the rounds of one radius
  together are refused for want of room or a corner. The refusal stands where the recess has a
  curved or leaning wall or an inward corner, where something stands in it, or where a round
  alone is refused or ends inside its block (#42295).
- **A polygon face taken whole.** A plane face bounded by straight edges, every one blended, is taken
  whole once the balls reach its deepest point (`NoteFitOfPolygonsTakenWhole`'s bound). This is
  judged before the corners and the trace, whose rails would have no length. The refusal names
  that depth, open.
- **A polygon face taken whole with a side left sharp.** A rib's two long top edges and the one at
  its end meet in a ridge too, but the bound above asks for every side. Once every route has refused,
  `open_limit` reads the size at which nothing is left of the face, its sharp sides kept in place,
  and at that size (or within its fit margin below) each blend is built alone and the bodies are
  intersected, as with all sides blended. A size above it by no more than the edges' tolerance counts
  as the limit: a round is then built at the limit, a chamfer at the size asked for. Only where each blend's ends run out through the sides
  beside them: past the far end of a shorter side a blend made alone may stop short, and the
  intersection would keep what it left.
- **A collapsed offset.** A ball as wide as a face it rolls on (a cylinder or sphere of its radius,
  with the ball inside) has its offset of that face collapsed onto the axis or centre, so its centre
  is fixed. The zone it sweeps ends in a section of the ball only where the plane through an end of
  the edge, square to it, holds that centre. Where the edge ends on a side face it crosses and that
  face holds the ball's one touch point on the other face, the round's end runs down to that point
  on the other face's edge with the side: its rail there is a point on the face's boundary and it
  takes the whole face, so that end is open too (a notch's floor rounded at the notch's radius,
  ending on a curved side through the notch's axis). A tray's seam and a cornered block's rim hold
  it at both ends and build. The middle edge of an arc's tangent chain, rounded at its round's radius,
  does not: refused, naming that radius, open. A larger ball that does not fit that face names it
  open the same way. An end where the chain runs on into another blended edge closes the zone:
  the Join there places the next round's section through the centre,
  and the piece is the ball's triangle (#2403). So the same middle edge in a chain with the
  upright and the arc's top edge builds at that radius. A face of no natural quadric (a B-spline)
  is read from its geometry at stations along the edge: as wide as the ball at every station, its
  offset collapses onto its focal curve as a cylinder's does onto its axis; at some stations only,
  or with its radius crossing the ball's between two, it is refused, naming its least radius there,
  open. Where the edge's points find the zone open, the face is read again where the ball touches
  it, at the contact of each station's section: a face that bends tighter than the ball only on the
  strip beside the edge, which the round takes away, has no offset collapsing where the ball rolls,
  and the round is traced (or collapses, as wide as the ball at every contact). A zone open at the
  contacts too is refused as the edge's points read it, naming the same radius. A ball the enclosure
  check refuses (`NotEnclosed`) names its size from the edge's points alone: the contacts only lift
  a refusal, and a ball refused already keeps the cap of the face's least radius along the edge
  (a leaning slot's end wall names its tip radius).
- **An open end of an overflow.** An overflow's open end whose end face does not cut the blend,
  and a trimmed blend that keeps no length where no corner takes any, names where the blend stays
  on its faces (`LargestSizeOnItsFaces`, open).
- **Where a closed edge's law starts.** A variable round runs its law from its edge's end nearest
  the start point. A closed edge's one vertex is only where the wall's seam ends, so where the start
  point lies on the closed edge, within the edge's tolerance, its law starts there, in the edge's
  own direction. A circle is read along its axis: a start on the cylinder through it starts the law
  at its point at that angle, so that a rim moved along its axis keeps its start. On a circular rim
  whose wall is a surface of revolution the seams there are turned
  until the vertex lies at that point, the law is laid from it in the turned rim's parameter, and
  the seams go back to their rulings after the round (`closed_rim::start_rim_at`). Such a round is
  one no earlier version built, so a law that turns where the rim closes is turned on first (by a
  quarter, or half a turn where it has no corner inside the rim, below), and joined as it closes
  only where that fails. A start
  point off the edge asks for no place on it: one start serves every edge of a fillet, and the
  Fillet window fills in a point of the first; and a start is a fixed point, which a part moved
  since has left. Such an edge's law is laid from its vertex, and so are a law of one radius and a
  start so near the vertex that the law started there changes no radius by more than the vertex's
  tolerance. Any other closed edge with its start point on it elsewhere (an ellipse's rim) is
  refused, saying so.
- **A closed edge's law ending at another radius.** A variable round of a closed edge ends twice at
  its one vertex: with a ball of the law's radius at the edge's start and one of its radius at the
  edge's end. Where the two balls are not one within the body's intersection tolerance (the Join's
  test, §3.2), no round has both radii there, and it is refused before the trace, naming the edge
  and both radii (`blend_refusal::law_ends_apart`). Each ball's centre stands its radius off the
  same face, so the centres stand at least the radii's difference apart whatever the faces' angle:
  a law refused has its balls apart, and one whose radii differ by less than the tolerance is
  traced as any other. This refusal names no size: what builds is a law whose two ends agree.
- **A closed edge's law turning where the edge closes.** A law of one radius but two slopes at a
  closed edge's vertex (1 to 2 and back to 1) gives the round two ends there that are two circles
  of one ball, a corner that the closed Join, in one section, does not build. The vertex is only
  where the wall's seam ends, so on a circular rim whose wall is a surface of revolution the seam
  is turned until the vertex lies where the law is smooth, the law is read on from there, the
  corner is built as any inside the edge, and the seam goes back to its ruling
  (`blend/closed_rim.rs`). This runs only after the round failed as it closes, so what built
  before keeps its result; on a rim turned for its start point it runs first (above). Not every
  such rim builds so yet: some rims of revolved arcs, a revolved spline wall's rim, and some steep
  laws of large radii on large rims (ends of 37 to 71 round rims of radius 259 to 397) are still
  refused (#29647). A law with no corner inside the edge (a smooth law) goes half a turn on. The
  round reads such a law along the rim's length where the law can be held to it, and a law with a
  corner inside in the edge's parameter, so the law is first taken along the rim's length as the
  round takes it (a law of the rim's own parameter) and that law is read on, round the rim twice
  from half a turn back: the turned round has at each point of the rim the radius the round as it
  closes would have, and its run-on past the turned vertex reads the law as it goes on round. A
  smooth law the round does not hold to the rim's length runs in the rim's parameter and is read
  on as a law with corners is. Any other closed edge keeps the refusal
  (`blend_refusal::law_corner_where_it_closes`), with the round's own failure as its cause.

The application shows the refusal and offers that size; it does not search by retrying builds.

## 4. The exact classes

Exact rational fixed-radius rolling-ball blends exist for exactly the configurations Dahl and
Krasauskas classify [9]; everything else gets the certified spine. One
classification replaced the old try-and-fall-through chain.

| faces | spine | surface, minimal bidegree |
|---|---|---|
| plane/plane | a line | the cylinder |
| plane/cylinder, plane square to a coaxial cylinder's axis, coaxial pairs | a circle | the torus |
| plane/cone at any angle (plane/cylinder as a limit) | a conic or a line | (4, 2) [9, Thms 6, 8, 9] |
| two cones with two touching points | a pair of conics | (6, 2) [9, Thms 16–18] |
| two cones or cylinders with one touching point | a singular quartic | (12, 2) [9, Thms 19–21] |
| cone/sphere (sphere/cylinder) with one touching point | a singular quartic | (8, 2) [9, Thm 22] |
| a round of the ball's radius (its offset collapsed onto its spine, a line or a circle) and a face whose offset crosses that spine (solidcore #2403) | a point | the ball's triangle, (4, 2) |
| two rounds of the ball's radius whose spines cross: two axes, or an axis or a torus's centre circle and a torus's | a point | the ball's arc between their contact circles, revolved about the line square to both |

A rational spine with a rational radius gives a real rational canal surface [35, Thm 5.1], and a
rolling ball on a surface with rational offsets along a rational rail is rational [35, §4]; minimal
degrees with the two rails as boundary are in [27], and the variable-radius cylinder and cone cases
in [24]. A pair whose offsets happen to touch at one radius is not taken as exact unless proved for
that radius. Between planes, the Gⁿ section is rational too (the feet are linear), and a Gⁿ section
with rotational symmetry is that section revolved; both are stored as rational surfaces. Between
planes the chord is the plane through the feet, and the chord with a sagitta (§2.2) the circular
cylinder through the feet's lines; both are exact, stored with bound 0.

## 5. Design decisions that shape behaviour

Each line is a decision the code holds to. Where common CAD practice is documented, the comparison is
given.

- **Default round: the circular G1 round.** The curvature round (G2) and orders up to 4 are
  selectable, never the default. Matches common CAD practice.
- **Round sections are exact rational circles**, not approximated arcs; expectations moved with
  them are re-derived, not loosened.
- **G2 shape: equal-area thumbweight per station**, with no user shape factor. Common CAD practice
  either offers a shape factor or fixes an undocumented shape.
- **Turn corners: Mitre by default, Swept as an option**; Swept at a sharp concave side edge refused
  with the radius that would pass. A crease by default with a rounded turn as an option matches the
  documented practice of most systems.
- **Three or more rounds of unequal radii at a vertex: Setback with a certified convex fill by
  default.** Common practice offers setback corners as an option the user sets up. The corners
  the two-pass planner takes (`blend_corner/mixed_saddle.rs`) are built in two passes instead.
  Among them is a round on the edge between two flat walls that leans on a flat face, smaller than
  the two equal rounds it meets there, all of one convexity: the two go first, and the smaller round
  runs on along their mitre to where their rails cross. That is the corner the rolling ball leaves,
  where the Setback takes off more. It keeps the Setback where the equal rounds use up the wall
  edge, where the selection also holds a corner built the other way round, its odd round first, and
  where a swept turn is asked. A round along the mitre that does not build is refused (from about
  three quarters of the equal rounds' radius on at some drafts, where the check for a round that
  breaks through a wall looks for the ball past the end of theirs): the Setback would take off more
  than the ball does, without a word.
  Others are the uprights between two whole rims of unequal radii, square to both faces and rounded
  no smaller than either rim: the uprights go first, and a rim of the upright's own radius closes
  the corner with a ball, a smaller one with a torus. Holes in the two faces don't matter. All
  the uprights picked have to be such, or none is built so.
  One more is built in two passes only where the single pass and every other route refuse the
  selection for a corner they do not build, as where a neighbouring mitre of the same rim cuts
  the Setback's setback off: a smaller round on an edge between two cylinders square to a plane
  whose whole rim is rounded with the larger radius, the three edges of one convexity. A
  selection that builds otherwise keeps its corners. In the two passes the rim
  goes first; its mitre above the wall leaves along the walls' common ruling and ends where the
  rails cross on the plane, and the smaller round runs on along it to that point, by its
  definition where the two rim rounds share one profile (§2.3; where their nets do not, it is
  skinned as before). That corner needs no setback. A swept turn asked for keeps the Setback.
- **The rounds of a ball stay in one pass.** Where a round overflows, it normally goes first and the
  others follow. A round that ends in a ball at its other end does not go alone: every round of that
  ball goes with it, and every asked round further along the same chain. Where they do not build
  together, the overflowing round goes first as before. A corner of unequal radii, or of convex and
  concave edges, has no ball and keeps the usual order.
- **Default setback: max(1.5 r, contact-line minimum + 0.25 r)**, grown automatically to the
  smallest scale that certifies; an explicit setback that does not fit is refused, naming the size.
  Common practice has the user enter it.
- **Mitre creases are graded G0.**
- **Ball corners are one rational patch on the sphere**, box corners included.
- **Overflow keeps the blend and moves the sharp edge**, matching the constant-radius overflow mode
  common CAD practice offers. A concave chamfer running past a tangent rim, or past the whole
  width of its floor, keeps the cliff edge and ends flush with its continued wall (§3.4).
- **A convex and a concave round meeting with the other edges sharp are designed to roll over,
  convex first** (§3.2; the Roll-over build provides it, and until it lands the corner is refused with
  `CornerUnsupported`, `session/trim_at_creases.rs`).
  The two orders give different solids, because rounding is an opening and filleting a closing and
  the two do not commute [37]; so the order is fixed by convexity, never by selection, and the other
  order is never tried. Convex first is T-FLEX's documented default and NX's recorded default,
  both on Parasolid [49, 50], and Creo's round-only transitions wrap one round around another
  the same way [51].
- **A boss or cut standing inside a round's band is kept** (its walls carried down to the round),
  as the "keep features" option of common practice; letting the round take it is a future option.
- **A partly selected tangent chain** rounds exactly the selected edges and ends at the smooth vertex
  with a real End. A vertex where the edge bends, within the tangency tolerance, is smooth. Where
  the edge it runs on into turns towards the blend, the blend runs on past the vertex and out of the
  part instead, ending on the end face. Not where the bend first takes that edge to the far side of
  the blended edge continued, deeper than the face's zone tolerance: the part there stands across
  the blend run on, which ends at the vertex (`blend_corner::end`, `run_on_leaves_the_part`).
- **Folds are refused, never trimmed**, naming the radius.
- **The user's geometry is never changed without consent**: no silent shrink, no auto-fit.
- **The round is stored as its definition** with a certified net.
- **No Chebyshev or Müntz bases for blends**: B-splines, in t = √s at a tangent end.
- **Parallel structure, serial for now**: chains, spines, stations, spans and corners are pure
  functions over immutable inputs with results in a fixed order, so the output is bit-identical
  whatever the thread count once threading is switched on.

## 6. Status

The rework lands in seven steps, each behind tests committed failing first.

| step | content | issue |
|---|---|---|
| 1 | the tangent end as an event; the end rib built outward, order 2 in t = √s; the march into P deleted | [#2243](https://github.com/tangency-labs/solidcore/issues/2243) |
| 2 | one classification of the exact rounds, each built as its rational surface; the try-chain deleted | [#2244](https://github.com/tangency-labs/solidcore/issues/2244) |
| 3 | one Gⁿ section generator (chord, circle, curvature) certified per span; variable rounds as the union of their balls | [#2250](https://github.com/tangency-labs/solidcore/issues/2250), [#2312](https://github.com/tangency-labs/solidcore/issues/2312), [#2318](https://github.com/tangency-labs/solidcore/issues/2318) |
| 4 | corners: Turn (Mitre, Swept), Join, Ball, End [#2273](https://github.com/tangency-labs/solidcore/issues/2273); Setback with its certified convex fill [#2310](https://github.com/tangency-labs/solidcore/issues/2310); the Ball on curved faces and the old corner code deleted [#2342](https://github.com/tangency-labs/solidcore/issues/2342); the End at a smooth vertex [#2358](https://github.com/tangency-labs/solidcore/issues/2358); mixed convexity [#2360](https://github.com/tangency-labs/solidcore/issues/2360); four or more rounds and open setbacks [#2359](https://github.com/tangency-labs/solidcore/issues/2359) | see each |
| 5 | fold and room checks, exact; refusals that name the size that fits | [#2273](https://github.com/tangency-labs/solidcore/issues/2273); remaining classes [#2401](https://github.com/tangency-labs/solidcore/issues/2401) |
| 6 | overflow trimmed at the crease, in place | [#2273](https://github.com/tangency-labs/solidcore/issues/2273) |
| 7 | the round stored as its definition, with a certified net; a round on a round; the Ball's sphere patch kept with its definition | [#2273](https://github.com/tangency-labs/solidcore/issues/2273), [#2298](https://github.com/tangency-labs/solidcore/issues/2298), [#2357](https://github.com/tangency-labs/solidcore/issues/2357); kept through the record [#2388](https://github.com/tangency-labs/solidcore/issues/2388) |

The code is in `crates/solidcore-blend/src/blend` (what the layers below name stays in
`crates/solidcore-kernel/src/blend`): `blend_corner` (classification and the corner events:
`ball`, `mixed`, `setback`, `swept`), `fillet_section` (the Gⁿ section generator, its definition and
certificate), `fillet_solver` (the trace and the §3.3 checks), `fillet_overflow` (the crease trim),
`fillet_exact` (the exact classes) and `blend_setback` (the setback fill); the definition's surface is
`crates/solidcore-kernel/src/surface/procedural_blend.rs`.

**Open work**, each a solidcore issue to claim:

| issue | topic |
|---|---|
| [#2400](https://github.com/tangency-labs/solidcore/issues/2400) | delete the old corner hierarchy |
| [#2361](https://github.com/tangency-labs/solidcore/issues/2361) | several concave rounds at one vertex; mixed corners with every edge blended |
| Curved Setback | the Setback beside curved faces (`blend_setback/curved.rs`). A certified unshifted fill keeps its original setbacks. For unequal rounds on a cylinder that need a lift, the free axial coefficient follows the chord between its neighbouring control points. If that curve reaches the trim, the construction looks for a proved fit in the coefficient range bounded by the face. The ledge corner is a Roll-over. |
| [#2344](https://github.com/tangency-labs/solidcore/issues/2344) | the least certifying setback scale; streamed QP rows |
| [#2346](https://github.com/tangency-labs/solidcore/issues/2346) | a G2 setback fill beside circular rounds |
| [#2347](https://github.com/tangency-labs/solidcore/issues/2347) | the G2 setback fill held convex |
| [#2348](https://github.com/tangency-labs/solidcore/issues/2348) | four blends over three faces |
| [#2349](https://github.com/tangency-labs/solidcore/issues/2349) | a closed edge meeting itself at an angle |
| [#2356](https://github.com/tangency-labs/solidcore/issues/2356) | a smooth Gⁿ interior on faces of finite smoothness |
| [#2401](https://github.com/tangency-labs/solidcore/issues/2401) | size the remaining refusal classes; refuse the collapsed offset |
| [#2402](https://github.com/tangency-labs/solidcore/issues/2402) | a round on a definition face; the fading end |
| [#2403](https://github.com/tangency-labs/solidcore/issues/2403) | a tangent chain over an earlier round's curved end curve fails |
| [#2404](https://github.com/tangency-labs/solidcore/issues/2404) | building near a refusal's size bound fails |
| [#2405](https://github.com/tangency-labs/solidcore/issues/2405) | follow-ups: refitted frames, exact plane∩cylinder/torus edges, pcurves, untested paths |
| [#2406](https://github.com/tangency-labs/solidcore/issues/2406) | a rail that rolls over a tangent edge before a smooth-vertex End. Built by the plan for one chain onto a plane where the end face meets the ball section at each smooth edge once or not at all, and for the corner of two chains of one radius past such an edge, each chain built alone and the two intersected, in a request whose edges are all convex (`blend/joint_corner.rs`; the intersection keeps what a round takes off and would lose what a concave edge's round adds). Open: an end face that crosses such a section twice; a chain's second such event (its end face reaching the section after next); a corner of two chains of two radii, or with a round on the edge between them; such a corner in a request that also rounds a concave edge, or between chains that meet in another corner too; chamfers; reached faces that are not planes and a second crossing onto another surface; one owner for the plan and the rail recovery |
| [#2388](https://github.com/tangency-labs/solidcore/issues/2388) | the definition kept through SolidCraft's record: a reopened or split round is solved on S |

## 7. Case gallery

The case gallery shows every fillet and chamfer case of the kernel corpus
(`crates/solidcore/tests/kernel_cases/fillets/`) with its render and its status: passes, refused as
the case expects, or known failing with its reason. It is the site's
[Kernel cases page](https://tangency-labs.github.io/solidcore/cases.html), which `crates/solidcore/tests/kernel_cases_gallery/build.py`
generates from the case entries, the renders beside them and `kernel_cases_known_failing/`; this page keeps
nothing about any case.

## 8. For contributors

- **Read first.** Read this page and [CONTRIBUTING.md](../CONTRIBUTING.md).
- **Claim first.** Pick an open issue from §6, say on it that you are taking it, and keep one topic
  per pull request.
- **Tests first.** Commit the failing test before the fix, in the area's existing test file under
  `crates/solidcore/tests` (or the known-failing list it joins), gated on values a wrong result
  would change: exact volumes, distances to the exact surface, seam angles, counts of faces and
  spans. Timings are machine-dependent and are never gates.
- **Root causes only.** Find why the construction is wrong and fix that. No special case for the
  failing input, no fallback to old code, no try-chain, no loosened expectation. Several failing
  corner cases usually share one cause; fix the cause.
- **Literature first.** Before designing a construction or a fix, check the literature; most of
  these problems have a published analysis. This page's bibliography is where references live; code
  comments and commit messages describe what the code does, not which paper it came from.
- **Exact or certified.** Every surface and curve you add is exact (analytic or rational) or
  certified against its definition with a stored bound. A sampled check is not a certificate.
- **Refuse with a size.** A new refusal returns the largest size that builds (`FitSize`), or
  says why there is none.
- **Every commit builds**, and the tests it touches pass or are listed known-failing with a reason.
- **Delete what the new construction replaces** in the same step, once nothing calls it.

## 9. Where it comes from, and how cases are reported

**Origin.** The blend was designed and first built in the SolidCraft fork of SMLib (2026-10 to
2026-11-02, v1.1.0-alpha), where its constructions replaced SMLib's fillet code. solidcore is based on
SMLib and continues from there on its own path: new construction is designed on its solidcore issue
and lands here. A step brought over from the fork unchanged keeps the fork's results bit for bit;
a step written or changed in solidcore sets its own baseline, graded by closed forms, geometric
checks and invariants, with the fork's numbers at most a cross-check. The issues below link back to
where each step started.

**The new construction replaces the old one; the old code is deleted.**
- A step lands as the default, with no `UpstreamFixes` flag (`AGENTS.md` §4b): the cases whose
  results change are listed in its pull request with why the new result is right.
- The old path is deleted in the same change, along with the flags and patches made to it. Nothing
  is kept as a fallback.
- Don't extend an old path; improve the construction that replaces it. Where the old path is still
  reached, bring over what changes behaviour now and name the pending deletion in the pull request.

**Order and claims.** Bring the steps over in order: each deletes code the next assumes gone. Claim
the issue before starting, keep the step's tests, and keep one topic per pull request. Coordination
is on [#2243](https://github.com/tangency-labs/solidcore/issues/2243).

**Cases are reported as they resolve, with images.** The [case gallery](#7-case-gallery) shows every
fillet and chamfer case with its state: passes, refused as expected, or known failing (with its
reason). When a pull request makes a case pass, or turns a known failure into a correct refusal, it
updates the case's entry (its expectation, and its `gallery_note` where the gallery needs to say
more), its file in `kernel_cases_known_failing/` and its render
(`crates/solidcore/tests/kernel_cases/<area>/<case>.jpg`) in the same pull request, never this page.
The render shows the case's issue: the view is chosen for it (the corner, the seam, the edge's end,
the spot refused or fixed), framed close on that region, with an inset of the whole part where it
helps. Not a fixed angle on the bounding box. A case whose state changes without a new render is not
accepted. A known failure keeps its reason until it passes.

| issue | step or topic |
|---|---|
| [#2243](https://github.com/tangency-labs/solidcore/issues/2243) | step 1: the tangent end as an event of the trace |
| [#2244](https://github.com/tangency-labs/solidcore/issues/2244) | step 2: one classification of the exact rounds; the try-chain deleted |
| [#2250](https://github.com/tangency-labs/solidcore/issues/2250) | step 3: one Gⁿ section generator; variable rounds as the union of their balls |
| [#2273](https://github.com/tangency-labs/solidcore/issues/2273) | steps 4 to 7: Ball and End/Join corners, fold and room checks with fit sizes, overflow in place, the round as its definition |
| [#2298](https://github.com/tangency-labs/solidcore/issues/2298) | a round on a round built as its definition |
| [#2310](https://github.com/tangency-labs/solidcore/issues/2310) | the Setback, certified convex and grown to fit |
| [#2312](https://github.com/tangency-labs/solidcore/issues/2312) | a Gⁿ certificate span no level can certify is halved at once |
| [#2318](https://github.com/tangency-labs/solidcore/issues/2318) | equal-area sums and thumbweights solved once each |
| [#2342](https://github.com/tangency-labs/solidcore/issues/2342) | the Ball on curved faces; old corner code deleted; the seam-angle measure |
| [#2357](https://github.com/tangency-labs/solidcore/issues/2357) | the Ball's sphere patch with its definition; a definition record for faces |
| [#2358](https://github.com/tangency-labs/solidcore/issues/2358) | the End at a smooth vertex; the side edge across a seam's vertex |
| [#2359](https://github.com/tangency-labs/solidcore/issues/2359) | four or more rounds at a vertex; open setbacks |
| [#2360](https://github.com/tangency-labs/solidcore/issues/2360) | the Mixed corner |
| [#2362](https://github.com/tangency-labs/solidcore/issues/2362) | clean under strict warnings |
| [#2363](https://github.com/tangency-labs/solidcore/issues/2363) | tests gated on counted work, not time |

## 10. References

Titles, pages or DOIs are given only where the project's reading notes record them; an entry without one is incomplete, not unpublished.

1. R. E. Barnhill, G. Farin, Q. Chen. Constant-radius blending of parametric surfaces. *Computing Suppl.* 8, Springer (1993) 1–20. doi:10.1007/978-3-7091-6916-2_1
2. R. E. Barnhill, S. N. Kersey. A marching method for parametric surface/surface intersection. *Computer Aided Geometric Design* 7(1–4) (1990) 257–280. doi:10.1016/0167-8396(90)90035-P
3. Bühler. On validated enclosures of parametric objects (title, venue and year not recorded). doi:10.1145/584458.584479
4. Bühler, Barth. On validated enclosures of parametric objects (title, venue and year not recorded). doi:10.1007/978-1-4757-6484-0_15
5. B. K. Choi. *Surface Modeling for CAD/CAM*. Elsevier (1991).
6. B. K. Choi, S. Y. Ju. Constant-radius blending in surface modelling. *Computer-Aided Design* 21(4) (1989) 213–220. doi:10.1016/0010-4485(89)90046-8
7. J.-H. Chuang, C.-H. Lin, W.-C. Hwang. Variable-radius blending of parametric surfaces. *The Visual Computer* 11 (1995) 513–525. doi:10.1007/BF02434038
8. H. E. I. Dahl. Piecewise rational parametrizations of canal surfaces. *Mathematical Methods for Curves and Surfaces 2012*, LNCS 8177, Springer (2014) 88–111. doi:10.1007/978-3-642-54382-1_6
9. H. E. I. Dahl, R. Krasauskas. Rational fixed radius rolling ball blends between natural quadrics. *Computer Aided Geometric Design* 29 (2012) 691–706. doi:10.1016/j.cagd.2012.06.008
10. DeRose. Technical report UCB/CSD-86-255, University of California, Berkeley (1985).
11. Filkins, Tuohy, Patrikalakis. *Engineering with Computers* 9 (1993) 49–62. doi:10.1007/BF01198253
12. J. A. Gregory, J. M. Hahn. A C² polygonal surface patch. *Computer Aided Geometric Design* 6(1) (1989) 69–75. doi:10.1016/0167-8396(89)90007-1
13. Hahn. Geometric continuous patch complexes. Brunel University technical report TR/05/87 (1987).
14. E. Hartmann. Gⁿ-blending with rolling ball contact curves. *Proc. Geometric Modeling and Processing 2000*, IEEE (2000) 385–389. doi:10.1109/GMAP.2000.838269
15. E. Hartmann. Numerical parameterization of curves and surfaces. *Computer Aided Geometric Design* 17(3) (2000) 251–266. doi:10.1016/S0167-8396(99)00050-3
16. E. Hartmann. Implicit Gⁿ-blending of vertices. *Computer Aided Geometric Design* 18 (2001) 267–285.
17. E. Hartmann. Parametric Gⁿ blending of curves and surfaces. *The Visual Computer* 17(1) (2001) 1–13. doi:10.1007/PL00013398
18. E. Hartmann. Gⁿ-continuous connections between normal ringed surfaces. *Computer Aided Geometric Design* 18 (2001) 751–770.
19. G. J. Hettinga, J. Kosinka. Multisided B-spline patches over extraordinary regions. *STAG 2020*, Eurographics (2020). doi:10.2312/stag.20201235
20. Hoffmann. The problems of accuracy and robustness in geometric computation. *IEEE Computer* 22(3) (1989). doi:10.1109/2.16223
21. Hoffmann. A dimensionality paradigm for surface interrogations. *Computer Aided Geometric Design* 7 (1990) 517–532. doi:10.1016/0167-8396(90)90013-H
22. Jackson. Boundary representation modelling with local tolerances. *ACM Symposium on Solid Modeling* (1995). doi:10.1145/218013.218067
23. S. K. Jaiswal, A. Ghosal, B. Gurumoorthy. An efficient algorithm for circular blending of edges. *ASME DETC 2001*, DETC01/DAC-21065 (2001).
24. M. Kazakevičiūtė, R. Krasauskas. Blending cylinders and cones using canal surfaces. *Nonlinear Analysis: Modelling and Control* 5 (2000) 77–89.
25. K. Kim, G. Elber. A symbolic approach to freeform parametric surface blends. University of Utah technical report (1995).
26. Kos, Martin, Várady. *Computer Aided Geometric Design* 17 (2000). doi:10.1016/S0167-8396(99)00043-6
27. R. Krasauskas. Minimal rational parametrizations of canal surfaces. *Computing* 79 (2007) 281–290. doi:10.1007/s00607-006-0204-0
28. Krawczyk. *Computing* 4 (1969). doi:10.1007/BF02234767
29. G. Lukács. Differential geometry of G1 variable radius rolling ball blend surfaces. *Computer Aided Geometric Design* 15 (1998) 585–613. doi:10.1016/S0167-8396(98)00006-5
30. G. Lukács, T. Hermann, T. Várady. Continuity and self-intersections of variable radius rolling ball blend surfaces. *Product Modeling for Computer Integrated Design and Manufacture*, IFIP (1997) 369–370. doi:10.1007/978-0-387-35187-2_31
31. Makino, Berz. *International Journal of Pure and Applied Mathematics* 4 (2003).
32. Moore. *SIAM Journal on Numerical Analysis* 14 (1977) 611–615. doi:10.1137/0714040
33. Neumaier. *Interval Methods for Systems of Equations* (1990). doi:10.1017/CBO9780511526473
34. N. M. Patrikalakis, T. Maekawa. *Shape Interrogation for Computer Aided Design and Manufacturing*. Springer (2002).
35. M. Peternell, H. Pottmann. Computing rational parametrizations of canal surfaces. *Journal of Symbolic Computation* 23 (1997) 255–266. doi:10.1006/jsco.1996.0087
36. K. Qin, Y. Li, C. Deng. Blending Bézier patch for multi-sided surface modeling. *Computer Aided Geometric Design* 105 (2023) 102222. doi:10.1016/j.cagd.2023.102222
37. J. R. Rossignac, A. A. G. Requicha. Constant-radius blending in solid modeling. *Computers in Mechanical Engineering* 3 (1984) 65–73.
38. P. Salvi. A circular parameterization for multi-sided patches. arXiv:2305.07534 (2023).
39. P. Salvi, T. Várady. G2 surface interpolation over general topology curve networks. *Computer Graphics Forum* 33(7) (2014) 151–160. doi:10.1111/cgf.12483
40. M. A. Sanglikar, P. Koparkar, V. N. Joshi. Modelling rolling ball blends for computer aided geometric design. *Computer Aided Geometric Design* 7(5) (1990) 399–414.
41. Stroud. *Boundary Representation Modelling Techniques*. Springer (2006). doi:10.1007/978-1-84628-616-2
42. T. Várady, C. M. Hoffmann. Vertex blending: problems and solutions. *Mathematical Methods for Curves and Surfaces II*, Vanderbilt University Press (1998) 501–527.
43. T. Várady, A. P. Rockwood. Vertex blending based on the setback split. *Mathematical Methods for Curves and Surfaces*, Vanderbilt University Press (1995).
44. T. Várady, A. Rockwood. Geometric construction for setback vertex blending. *Computer-Aided Design* 29(6) (1997) 413–425. doi:10.1016/S0010-4485(96)00070-X
45. T. Várady, A. Rockwood, P. Salvi. Transfinite surface interpolation over irregular n-sided domains. *Computer-Aided Design* 43 (2011) 1330–1340. doi:10.1016/j.cad.2011.08.028
46. J. Vida, R. R. Martin, T. Várady. A survey of blending methods that use parametric surfaces. *Computer-Aided Design* 26(5) (1994) 341–365. doi:10.1016/0010-4485(94)90023-X
47. X. Ye, H. Nowacki. Ensuring compatibility of G²-continuous surface patches around a nodepoint. *Computer Aided Geometric Design* 13(9) (1996) 931–949.
48. G. Farin. *Curves and Surfaces for CAGD: A Practical Guide*, 5th ed. Morgan Kaufmann (2002): rational Bézier patches, their convex hull and subdivision.
49. Siemens. *NX Open .NET reference*, NX 12: `EdgeBlendBuilder` (blend order, roll-over and overflow options). https://docs.plm.automation.siemens.com/data_services/resources/nx/12/nx_api/custom/en_US/nxopen_net/class_n_x_open_1_1_features_1_1_edge_blend_builder.html; a recorded journal with the default settings: https://nxjournaling.com/node/1776
50. Top Systems. *T-FLEX CAD 17 help*: edge blend order and blending at vertices. https://tflex.com/help/eng/T-FLEX%20CAD/17/14_edgeblend_additional_order.htm, https://tflex.com/help/eng/T-FLEX%20CAD/17/14_edgeblend_theory_order.htm
51. PTC. *Creo Parametric 9.0 help*: round transition types. https://support.ptc.com/help/creo/creo_pma/r9.0/usascii/part_modeling/part_modeling/Round_Transition_Types.html
52. Top Systems. *T-FLEX CAD 17 help*: overflow processing of edge blends. https://tflex.com/help/eng/T-FLEX%20CAD/17/blendedges_overflowprocessing.htm
53. J. R. Rossignac, A. A. G. Requicha. Offsetting operations in solid modelling. *Computer Aided Geometric Design* 3 (1986) 129–148.
