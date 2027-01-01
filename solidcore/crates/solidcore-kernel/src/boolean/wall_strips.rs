//! The strips of two parallel cylinder walls that overlap past touching by a hair, merged by
//! their proved distance (not upstream, SolidCraft #18235).
//!
//! Two parallel cylinders whose walls overlap past touching by `δ = r₁ + r₂ − d` (`d` the
//! distance between their axes) cross in two lines `2√(2δ r₁ r₂ / (r₁ + r₂))` apart, and
//! between them each wall lies inside the other cylinder, within `δ` of its wall, along a thin
//! strip (docs/booleans.md §6, "Circles a hair less than tangent"). Up to the contact tolerance
//! ([`contact_tol_3d`]) the walls touch along one line and there is no strip. Past it and up to
//! twice the intersection tolerance (`2 * xsect_tol_3d`, as [`band_witness`] reads a crossing
//! band) the walls cross, the strips are imprinted, and every point the classification of the
//! remaining faces takes on a strip's edges (the crossing lines on the other wall, the rim arcs
//! on the other's end faces) lies on the other operand's boundary, which gives no class
//! (`classify_remaining`, `merge/p4.rs`, #6472), while the radial sector at a crossing line
//! steps off to the sum of the two edges' tolerances (`xsect_tol_3d`), so an overlap at or just
//! past `xsect_tol_3d` (including a nominal `xsect_tol_3d` overlap nudged past it by coordinate
//! rounding before the temporary origin shift, SolidCraft #34643) still leaves the two walls
//! within or barely past the step-off threshold and reads either side (`classify_edge_faces`):
//! the strips were kept or dropped as the flood left them, and the result was not a closed
//! solid. The overlap past the contact tolerance is a real overlap, so the strips are merged:
//! each is classified as what lies just inside the other wall, where the other operand's
//! material is (a union drops both strips and joins the walls along the crossing lines into one
//! solid; a difference keeps the tool's strip as the groove's floor).
//!
//! **The proof** ([`strip_witness`]). The strip is merged only where the distance between it
//! and the other wall is proved within twice the intersection tolerance over the whole strip,
//! from the definitions, not from samples. Let face `f` lie on the cylinder of radius `r₁` about
//! an axis, and the other operand's face `g` on a cylinder of radius `r₂` about a parallel axis
//! at distance `d`. A point of `f`'s cylinder at angle `φ` from the direction towards `g`'s
//! axis lies at distance `ρ(φ) = √(d² + r₁² − 2 d r₁ cos φ)` from `g`'s axis, increasing in
//! `|φ|` on `[0, π]`; so every point of `f`'s cylinder lies at least `d − r₁ = r₂ − δ` from it,
//! within `δ` inside `g`'s wall. `f`'s edges must be lines along the axis (rulings) and circles
//! on `f`'s cylinder (cross sections), evaluated at the edge curves' own endpoints and midpoints
//! (a shared seam vertex may sit off `f`'s cylinder within its vertex tolerance), and each curve
//! endpoint and midpoint must lie within `r₂ + t` of `g`'s axis, `t` the intersection tolerance,
//! read as every contact site reads a distance ([`within_contact_tol`]). Those points lie in the
//! window `|φ| ≤ α`, `cos α = (d² + r₁² − (r₂ + t)²) / (2 d r₁)`, and `α` must be under `π / 4`:
//! an arc whose ends and middle lie in such a window lies in it (one that left it through
//! `φ = π` would turn more than `2π − 2α`, and its middle would lie more than `π − 2α > α` from
//! the window's middle), and so does a ruling, and so does the face they bound (its rims are
//! its edges). Over the face, then, `r₂ − δ ≤ ρ ≤ r₂ + t`: within `max(δ, t)` of `g`'s wall,
//! both sides proved. Every cross-section arc's midpoint must lie strictly inside `g`'s cylinder
//! (`ρ < r₂`), excluding an outside sliver between a crossing line and a nearby seam edge; at
//! least one ruling must lie on `g`'s wall (a crossing line); and `f`'s heights must lie within
//! `g`'s, so `g` is the wall the strip lies along, not one beyond its ends.
//!
//! **The class.** The strip lies within the tolerance of `g`'s wall on the side of `g`'s axis,
//! so it takes the class of the point `w` a hundred intersection tolerances (and under half
//! `r₂`) further in from the strip's middle, clear of `g`'s boundary; the caller
//! (`strip_region`, `merge/p4.rs`) classifies `w` against the other operand with the boundary
//! solve, as it classifies the edge points, before the radial sector at a common edge and
//! before the edge points of a remaining face. A face that is no such strip is classified as
//! before.
//!
//! **Two coaxial surfaces of revolution** ([`band_witness`], #29896, #34750). Two surfaces
//! about one axis whose meridians (their sections in a half plane through the axis) cross at
//! two points a short chord `c` apart cross in two circles about the axis, and between them each
//! surface lies within a hair of the other along a band all round: a sphere centred on the axis
//! of a cone or a cylinder, whose radius is a hair more than its centre's distance from the
//! wall; a torus about the axis of a cylinder, a cone or a sphere centred on it, or of a plane
//! square to it, a hair past touching. Every point of a band's edges lies on the other
//! operand's boundary, as a strip's does. The proof is of the whole bands: `f` and the other
//! operand's face `g` must each have just the same two circles for edges, each closed, and at
//! most a seam from one to the other. A face is connected and crosses no edge of its own, so
//! each is all of its surface between the circles, and a torus's (whose tube the circles cut in
//! two arcs, not three pieces) must hold the middle of the arc over the chord. In the half plane
//! each meridian is a line (a cone's or a cylinder's side, a plane square to the axis) or a
//! circle (a sphere's, a torus's), through both of the circles' points, so a circle's centre lies
//! on the chord's bisector and, as `ρ(φ)` above, the distance from a point of the chord's
//! bisector to the points of the circle grows away from it: the farthest the two arcs lie apart
//! is on the bisector, the difference of their offsets off the chord's middle, each the arc's
//! sagitta `s = ρ − √(ρ² − c²/4)` on the side away from its centre (a line's is zero): `s` for a
//! line and a circle, `s₁ + s₂` for two circles bulging apart, `|s₁ − s₂|` for two bulging one
//! way. That must be within twice the intersection tolerance (the points the radial sector steps
//! to at a crossing circle are read to the tolerance of both surfaces), and the chord's middle
//! more than half a circle's radius from its centre. The circles must be the same, and on both
//! surfaces, to half of that: a sphere's rim beside a bore's, 1.5e-5 from it, with the circle the
//! two cross in 2e-5 above, bounds two such bands that share one circle and do not bulge past
//! each other. The witness lies off the middle of `f`'s arc on the bisector, on the side away
//! from `g`'s arc. Its region is the one `g` bounds on that side, read from `g`'s own two sides
//! ([`region_beside`]).
//!
//! A torus's own seam circle, its outer equator, splits a band there into two faces ([`bands`]).
//! Two faces of one torus or sphere that share a circle are together such a band where the
//! circle lies between the band's two along the chord and each face holds the middle of the arc
//! over its own two circles: the two arcs then make up the arc over the chord, and the bound
//! above is of all of it. Each face's witness lies off the middle of its own arc, along the
//! chord's normal, so the two are classified alike.
//!
//! **A plane crossing a plane at a small angle** ([`plane_strip_witness`], #32349). A plane
//! face that crosses a plane face of the other operand along a line, and on one side of the
//! crossing runs on within the intersection tolerance of it to an edge of its own (a block's
//! side drafted until the top edge stops a hair inside a box's wall: the side crosses the wall
//! `δ / sin θ` below the edge, the edge `δ` inside it), leaves a strip between the crossing and
//! that edge, and the other operand's plane a strip beside it. The edge lies on the other
//! face by the summed tolerances and is imprinted there, so each strip is bounded by two edges
//! on the other face's boundary, and the radial sector at either, stepped off within the
//! tolerance, reads past the strip's far edge to where the planes have crossed: the strips
//! were kept, four faces met at the crossing line, and the merge refused. The distance to a
//! plane is affine, so a plane face whose edges are lines lies between its vertices'
//! distances from the other plane: where every vertex lies within the intersection tolerance
//! of it, all on one side past the rounding (the crossing's vertices on it to the contact
//! tolerance), and some edge of the face lies on it to the contact tolerance (the crossing),
//! the whole face does. Its vertices' feet must fall within the other face's box, so that face
//! is the one the strip lies along. Unlike two cylinders crossing, where each strip lies inside
//! the other operand, the two strips here lie on opposite sides: the side is read from the
//! vertices, and the witness lies a hundred intersection tolerances off a point of the strip
//! on that side. That point is the crossing's middle stepped across it, in the face's plane,
//! half the way to the nearest other edge of the face that line meets, so it lies in the face
//! whatever its outline (the vertices' mean of a U-shaped face, notched where the other
//! operand's face has a notch, lies over the notch, where the other operand has no material:
//! #32502's review). The point must classify into the face and its foot into the other face,
//! against their loops; a face whose point does not is left to the radial sector. The planes
//! must cross: two parallel planes within the tolerance are the coincident case of
//! docs/booleans.md §5, and so are two whose gap changes by no more than the intersection
//! tolerance across both faces' box (the sine of their angle times its diagonal): they part
//! nowhere either face reaches (two ribs' sides drawn at one angle from rounded points, 1.3e-7
//! rad apart, which taken for strips lost the ring's rib side from a union). So are two that the
//! radial sector reads as one surface and that cross at no line both bodies run on past
//! ([`crosses_through`]): two walls sharing a corner, each one's end within the tolerance of the
//! other's side at any height (#38927). And the two faces
//! must bound their bodies on the same side (outward normals within a quarter turn): each body
//! then runs on into the other
//! past the strip, as the block's top runs into the box. Two faces facing each other are two
//! bodies touching along a sliver within the tolerance (two cubes, one turned a few degrees,
//! whose faces stay within the tolerance across a strip), which stays a contact: their overlap
//! is under the tolerance everywhere.
//!
//! **Two walls crossing at an angle** ([`crossed_strip_witness`], #31835). Two cylinders whose
//! axes are not parallel and pass each other at `d = r₁ + r₂ − δ` cross in one small loop about
//! their common perpendicular, and each wall's patch inside the loop lies inside the other
//! cylinder. Every point of `f`'s cylinder lies at least `d − r₁ = r₂ − δ` from `g`'s axis. The
//! distance to a line is convex, so each edge of `f` lies within the farthest of its hull's
//! points from `g`'s axis; where all of those lie within `r₂ + t`, so does `f`'s whole boundary.
//! At angle `φ` from the perpendicular and height `s` along `f`'s axis, that distance is
//! `√((d − r₁ cos φ)² + (r₁ sin φ cos θ − s sin θ)²)`, `θ` the angle of the axes: the points of
//! the cylinder within `r₂ + t` have `cos φ ≥ (d − r₂ − t) / r₁` and, at each such `φ`, `s` in
//! one bounded interval, so they form a disc, and a bounded face whose boundary lies in a disc of
//! an unbounded cylinder lies in it. So `f` lies within `max(δ, t)` of `g`'s wall. It must
//! hold its point on the common perpendicular, which lies `δ` inside `g`'s wall, and `g` the
//! point of its own wall there, so `f` is the patch inside and not a sliver beside it. None of
//! this says what else the other operand has beyond `g`: a tube whose bore lies 0.001 inside its
//! outer wall has no material a hundred tolerances in. So the witness steps no more than half the
//! way to the nearest other face of that operand, and where that is under the intersection
//! tolerance the patch is left to the radial sector ([`step_short_of_other_faces`]).
//!
//! The witness is read only by [`ContactReading::CrossedStrips`], a second attempt: the radial
//! sector builds some of these cuts that the witness loses, and which ones turns on the rounding.
//! Any other reading leaves the patch as it is and notes that such walls were met, so where that
//! answer does not stand the caller can run the operation again
//! ([`crate::kernel::ContactReadings::others`]).
//!
//! **Two plane faces touching along a strip** ([`touching_strip`], #40612). Where two bodies
//! stand against each other, one a hair turned or a corner of it a hair inside the other's wall,
//! the imprint can leave a face of each with the same edges, no point of either farther than the
//! intersection tolerance from the other's plane. The radial sector reads such a pair as
//! coincident only up to the coincidence tolerance, half of that. Past it, the sector takes each
//! face's side from the angle the faces leave the edge at, as if both planes went through the
//! edge. They do not: an edge 1.5e-5 inside the wall is related to the line on the wall beside
//! it, and the face rises from there to the wall, so by its angle it lies outside a body that it
//! lies inside. The union kept both faces, four met at that edge, and it was refused. The pair
//! is one patch within the tolerance, so it can be taken as coincident, and both faces decided
//! together: a union and an intersection drop both, a difference keeps the first body's. The
//! proof is that of a strip: every edge of either face is a line, so each face lies within the
//! hull of its corners, all of which lie within the tolerance of the other plane.
//!
//! Two such faces that bound their bodies on the same side are one patch too: a wall's end along
//! the side of another wall it shares a corner with, 1.1e-5 off it at its other corner. There the
//! strip rule above, read for one face, and the sector, read for the other, could disagree
//! (walls of two heights). A union and an intersection keep one copy, a difference none.
//!
//! Two planes that cross inside such a pair can also be resolved by the angles at the edges, with
//! the strip or wedge between them kept, up to the tolerance thick (#32349). So this reading is only
//! for an operation done again after the first answer did not stand
//! ([`crate::kernel::ContactReadings::one_patch`]).
//!
//! **Two planes that cross at another edge** ([`planes_cross_at_another_edge`], #32811). Where two
//! plane faces cross at a hair's angle, an edge of one can lie within the intersection tolerance
//! of the other's plane and be related to an edge there, though the planes cross elsewhere: a
//! blind round hole cut again by a cylinder tilted 5e-6 rad has two floors that cross along a
//! diameter and lie 1.5e-5 apart at the far side of their rims. The radial sector at the rim steps
//! off it towards the crossing, where the planes come together. So they never part there, and
//! the pair reads as coincident, or the angle the faces leave the rim at puts the face on the wrong
//! side. At the crossing both planes go through the edge, and the exact angle between them
//! tells the side. So a face with another common edge that is such a crossing, a line on both
//! planes where only plane faces meet, nearer to both planes than the rim is, is classified there, in an operation that failed with it
//! classified at the rim ([`crate::kernel::ContactReadings::at_crossings`]): the rim's sector can be
//! right too, and where it finds the two faces coincident it also draws the one's edges in the other.
//! Planes at a wider angle than the one the sector's steps read as none
//! (`LEAVING_TOGETHER_ANGLE`, 0.01°) are left to the sector.
//! The faces must be proved to part (`faces_on_other_surfaces`): two that stay within the
//! coincidence tolerance of each other are one surface (docs/booleans.md §5).
//!
//! | Rust | What |
//! |------|------|
//! | [`planes_cross_at_another_edge`] | whether a plane face's side is read at another common edge, where it crosses the other plane |
//! | [`touching_strip`] | the face of the other operand that a face touches along such a strip |
//! | [`strip_witness`] | where a face is such a strip or band of a wall of the other operand, the point whose class it takes |
//! | [`outside_sliver`] | whether a cylinder wall lies just outside a wall of the other operand, within the tolerance |
//!
//! Deviations: not upstream. Two parallel or skew cylinders only from outside each other (two
//! bosses, two holes or a boss and a hole crossing by a hair, not one cylinder inside another);
//! coaxial bands only between cones, cylinders, planes square to the axis, spheres centred on it
//! and tori about it, and only bands all round (not one a plane cuts through), each one face or,
//! on a sphere or a torus, two that share a circle; two planes only where every edge of the strip
//! is a line.
//!
//! **The two slivers beside such a crossing** ([`outside_sliver`], #37662). Where an edge lies
//! just outside a crossing line of two parallel cylinders (a cylinder's seam a fiftieth of the
//! overlap's half width past it), it lies on the other wall within the tolerance and is imprinted
//! there. Each wall then has a sliver between the crossing and that edge, the two within the
//! tolerance of each other and bounded by the same edges. Read apart, one was kept and the other
//! deleted, and the result had a face with the same region on both of its sides. They are one
//! coincident pair, and the merge classifies them together (`classify_outside_slivers`).
//!
//! **Two skew cylinders crossing by a hair** ([`crossed_cylinder_lens_witness`], #34616). Two
//! cylinders with non-parallel unit axes `A₁`, `A₂` (`|A₁ × A₂| > PARALLEL`), radii `r₁`, `r₂`,
//! and shortest axis distance `d = r₁ + r₂ − δ` (`0 < δ ≤ 2 t`, past the contact tolerance) meet
//! in an elliptical loop around their closest-approach points `P₁` on `A₁` and `P₂` on `A₂`
//! (`P₂ − P₁ = d n`, `n` the unit common perpendicular). Every point `X` on cylinder 1 has
//! squared distance `ρ₂(X)² = (d − r₁ cos φ)² + q(u, φ)² ≥ (d − r₁)² = (r₂ − δ)²` from axis 2,
//! so cylinder 1 never enters cylinder 2 deeper than `δ`, and the set `{ρ₂ ≤ r₂ + t}` on
//! cylinder 1 is a single disk around `M₁ = P₁ + r₁ n` inside the quarter-turn window
//! `(X − P₁) · n ≥ r₁ / √2`. Because `X ↦ ρ₂(X)` is convex and `X ↦ (X − P₁) · n` is affine,
//! proving every vertex, line endpoint, and positive-weight rational Bézier control point of `f`'s
//! single loop inside `{ρ₂ ≤ r₂ + t}` and that window proves the entire boundary of `f` lies in
//! that disk; `M₁ ∈ f`, the antipode `P₁ − r₁ n ∉ f`, and `M₂ = P₂ − r₂ n ∈ g` prove `f` is the
//! lens inside `g`, so `f` takes the class of `M₁ + step · n` inside `g`.

use crate::boolean::merge::p4::points_in_face;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::tol::{contact_tol_3d, within_contact_tol, xsect_tol_3d, SmallTopoType};
use crate::kernel::{ContactReading, Kernel};
use crate::math::{det, Point3, Vec3};
use crate::nurbs::knots::Side;
use crate::nurbs::math::gamma;
use crate::query::distance_bound::{
    face_distance_lower_bound, plane_distance_lower_bound, sphere_distance_lower_bound,
};
use crate::query::edge::{LEAVING_TOGETHER_ANGLE, PLANES_TOGETHER_ANGLE, SECTOR_CLEAR_ANGLE};
use crate::query::face::p1::faces_on_other_surfaces;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as bp1;
use crate::topology::face::p2::face_side_regions;
use crate::topology::face::{self, p4 as face4};
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, RegionId, VertexId};

const OP_CROSSED_CYLINDER: &str = "boolean::wall_strips::crossed_cylinder_lens_witness";
const OP_LIES_ALONG: &str = "boolean::wall_strips::plane_lies_along_wall";

/// The length of the cross product of two unit axes, or of a unit axis and a ruling's unit
/// direction, within which they are parallel.
const PARALLEL: f64 = 1.0e-9;

/// How far in from the strip the witness lies, in intersection tolerances.
const WITNESS_STEP: f64 = 100.0;

/// A face's cylinder: a point of its axis, its unit axis and its radius.
#[derive(Clone, Copy)]
struct Cylinder {
    origin: Point3,
    axis: Vec3,
    radius: f64,
}

impl Cylinder {
    /// The distance of `p` from the axis.
    fn off_axis(&self, p: Point3) -> f64 {
        let v = p - self.origin;
        (v - v.dot(self.axis) * self.axis).length()
    }

    /// The point of the cylinder nearest `p`; `None` for a point on the axis.
    fn nearest(&self, p: Point3) -> Option<Point3> {
        let v = p - self.origin;
        let out = v - v.dot(self.axis) * self.axis;
        let off = out.length();
        (off > 0.0).then(|| p + ((self.radius - off) / off) * out)
    }

    /// The height of `p` along the axis.
    fn height(&self, p: Point3) -> f64 {
        (p - self.origin).dot(self.axis)
    }
}

/// What the edges of a face on a cylinder are: the curve endpoints and middles of all of them,
/// the endpoint pairs of its rulings, and the curve midpoints of its cross-section arcs.
struct Boundary {
    points: Vec<Point3>,
    rulings: Vec<[Point3; 2]>,
    arc_middles: Vec<Point3>,
}

/// Whether `b` has at least one non-infinite solid region. An open sheet (such as a cylinder
/// wall used to split a solid) has none, so "the material just inside the other wall" does not
/// exist on `opposite` (PR #35423).
pub(crate) fn has_solid_region(b: &Brep) -> Result<bool> {
    let infinite = b.infinite_region();
    b.any_region(|id, r| Some(id) != infinite && r.is_void() == 0)
}

/// What tells the class of a strip or band ([`strip_witness`]).
#[derive(Clone, Copy)]
pub(crate) struct Witness {
    /// The point whose class it takes.
    pub(crate) point: Point3,
    /// The region of the other operand that point is in, where that operand's own wall tells it.
    pub(crate) region: Option<RegionId>,
}

impl From<Point3> for Witness {
    fn from(point: Point3) -> Self {
        Self {
            point,
            region: None,
        }
    }
}

/// Where face `f` of `source` is a strip of a wall of `opposite` (the module's proof): the
/// point whose class it takes, a hundred intersection tolerances inside that wall from the
/// strip's middle; `None` where it is not proved to be one or `opposite` is not a solid.
///
/// # Errors
///
/// Those of the queries of the faces, edges, vertices and curves.
pub(crate) fn strip_witness(
    k: &Kernel,
    source: &Brep,
    f: FaceId,
    opposite: &Brep,
) -> Result<Option<Witness>> {
    if !has_solid_region(opposite)? {
        return Ok(None);
    }
    if let Some(witness) = band_witness(k, source, f, opposite)? {
        return Ok(Some(witness));
    }
    if let Some(witness) = plane_strip_witness(k, source, f, opposite)? {
        return Ok(Some(witness.into()));
    }
    let Some(own) = cylinder(source, f)? else {
        return Ok(None);
    };
    if let Some(witness) = crossed_strip_witness(k, source, f, opposite, &own)? {
        return Ok(Some(witness.into()));
    }
    let contact = contact_tol_3d(k);
    let reach = xsect_tol_3d(k, SmallTopoType::NormalSize);
    // the candidate walls first, from the surfaces alone (a face of another kind, or a wall
    // not parallel, or not crossing within twice the intersection tolerance, costs no edge
    // evaluation); the band is read exactly below
    let mut walls = Vec::new();
    for &g in opposite.face_list() {
        k.check_cancelled("boolean::wall_strips::strip_witness")?;
        let Some(wall) = cylinder(opposite, g)? else {
            continue;
        };
        if own.axis.cross(wall.axis).length() > PARALLEL {
            continue;
        }
        let distance = wall.off_axis(own.origin);
        let overlap = own.radius + wall.radius - distance;
        if distance > 0.0 && overlap > 0.0 && overlap <= 3.0 * reach {
            walls.push((g, wall, distance, overlap));
        }
    }
    if walls.is_empty() {
        return Ok(crossed_cylinder_lens_witness(k, source, f, &own, opposite)?.map(Witness::from));
    }
    let Some(boundary) = boundary(k, source, f, &own)? else {
        return Ok(crossed_cylinder_lens_witness(k, source, f, &own, opposite)?.map(Witness::from));
    };
    for (g, wall, distance, overlap) in walls {
        let size = boundary
            .points
            .iter()
            .fold(own.origin.max_dimension(), |m, p| m.max(p.max_dimension()))
            .max(wall.origin.max_dimension())
            + own.radius.max(wall.radius);
        // Past the contact tolerance and up to twice the intersection tolerance, as `band_witness`
        // reads a crossing band: the radial sector at a crossing line steps off to the sum of the
        // two edges' tolerances (`reach`), so an overlap at or just past `reach` (including a
        // nominal `reach` overlap nudged past it by coordinate rounding before the temporary origin
        // shift) still leaves the two walls within or barely past the step-off threshold.
        if within_contact_tol(overlap, contact, size)
            || !within_contact_tol(overlap, 2.0 * reach, size)
        {
            continue;
        }
        // the window the edges' points must lie in is under a quarter turn
        let far = wall.radius + reach;
        let cos_window = (distance * distance + own.radius * own.radius - far * far)
            / (2.0 * distance * own.radius);
        // (a NaN window is no window)
        if cos_window.is_nan() || cos_window < core::f64::consts::FRAC_1_SQRT_2 {
            continue;
        }
        let inside = |p: &Point3| {
            let rho = wall.off_axis(*p);
            rho <= wall.radius || within_contact_tol(rho - wall.radius, reach, size)
        };
        let on_wall =
            |p: &Point3| within_contact_tol((wall.off_axis(*p) - wall.radius).abs(), reach, size);
        // Each cross-section arc of a strip inside `wall` connects points with |φ| ≤ φ_cross and
        // distinct angles, so its midpoint has |φ_mid| < φ_cross and lies strictly inside `wall`
        // (ρ < wall.radius), whereas an outside sliver between a crossing line and a nearby edge
        // has its arc midpoint outside `wall` (ρ > wall.radius).
        let strictly_inside = |p: &Point3| wall.off_axis(*p) < wall.radius;
        if !boundary.points.iter().all(inside)
            || !boundary.arc_middles.iter().all(strictly_inside)
            || !boundary
                .rulings
                .iter()
                .any(|[a, b]| on_wall(a) && on_wall(b))
        {
            continue;
        }
        let Some((low, high)) = vertex_heights(opposite, g, &wall)? else {
            continue;
        };
        if !boundary.points.iter().all(|p| {
            let h = wall.height(*p);
            h >= low - reach && h <= high + reach
        }) {
            continue;
        }
        // the witness: from the strip's middle, towards `g`'s axis
        let gap = wall.origin - own.origin;
        let towards = (gap - gap.dot(own.axis) * own.axis) / distance;
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in &boundary.points {
            let h = own.height(*p);
            lo = lo.min(h);
            hi = hi.max(h);
        }
        let step = (WITNESS_STEP * reach).min(0.5 * wall.radius);
        let middle = own.origin + (0.5 * (lo + hi)) * own.axis;
        return Ok(Some((middle + (own.radius + step) * towards).into()));
    }
    Ok(crossed_cylinder_lens_witness(k, source, f, &own, opposite)?.map(Witness::from))
}

/// Whether face `f` of `source` is a cylinder's wall ([`outside_sliver`]).
///
/// # Errors
///
/// Those of the query of the face.
pub(crate) fn is_cylinder_wall(source: &Brep, f: FaceId) -> Result<bool> {
    Ok(cylinder(source, f)?.is_some())
}

/// Whether the cylinder wall `f` of `source` lies just outside the parallel cylinder wall `g` of
/// `opposite` over its whole extent, within the intersection tolerance of it (#37662): the piece
/// between a line two cylinders cross in by a hair and an edge near it (a cylinder's seam).
///
/// A point of `f`'s cylinder at the angle `φ` from the line between the two axes lies
/// `ρ(φ)² = d² + r² - 2 d r cos φ` from `g`'s axis, which grows with `|φ|`. So the points within
/// the tolerance `t` of `g`'s cylinder or inside it are one window about that line, and a face
/// whose rulings and cross-section arcs lie in the window lies in it whole (each point of an edge
/// is read at the point of `f`'s cylinder nearest it, at the same angle). Its arcs' middles
/// lie outside `g`'s cylinder, as those of the strip inside it ([`strip_witness`]) lie inside.
///
/// # Errors
///
/// Those of the queries of the faces, edges and curves.
pub(crate) fn outside_sliver(
    k: &Kernel,
    source: &Brep,
    f: FaceId,
    opposite: &Brep,
    g: FaceId,
) -> Result<bool> {
    let (Some(own), Some(wall)) = (cylinder(source, f)?, cylinder(opposite, g)?) else {
        return Ok(false);
    };
    let contact = contact_tol_3d(k);
    let reach = xsect_tol_3d(k, SmallTopoType::NormalSize);
    let distance = wall.off_axis(own.origin);
    let overlap = own.radius + wall.radius - distance;
    if own.axis.cross(wall.axis).length() > PARALLEL || !(distance > 0.0 && overlap > 0.0) {
        return Ok(false);
    }
    // the window is under a quarter turn, as in `strip_witness`
    let far = wall.radius + reach;
    let cos_window =
        (distance * distance + own.radius * own.radius - far * far) / (2.0 * distance * own.radius);
    if cos_window.is_nan() || cos_window < core::f64::consts::FRAC_1_SQRT_2 {
        return Ok(false);
    }
    let Some(mut boundary) = boundary_within(k, source, f, &own, reach)? else {
        return Ok(false);
    };
    // an edge drawn from the other operand lies on its wall, not on this one
    for p in boundary.points.iter_mut().chain(&mut boundary.arc_middles) {
        let Some(on_own) = own.nearest(*p) else {
            return Ok(false);
        };
        *p = on_own;
    }
    let size = boundary
        .points
        .iter()
        .fold(own.origin.max_dimension(), |m, p| m.max(p.max_dimension()))
        .max(wall.origin.max_dimension())
        + own.radius.max(wall.radius);
    if within_contact_tol(overlap, contact, size) {
        return Ok(false);
    }
    let on_wall =
        |p: &Point3| within_contact_tol((wall.off_axis(*p) - wall.radius).abs(), reach, size);
    Ok(boundary.points.iter().all(on_wall)
        && boundary
            .arc_middles
            .iter()
            .all(|p| wall.off_axis(*p) > wall.radius))
}

/// Where face `f` of `source` on cylinder `own` is the shallow lens cut into a skew cylinder
/// face of `opposite` (module doc, "Two skew cylinders crossing by a hair"): the point whose
/// class it takes, a hundred intersection tolerances inside that wall from the lens centre `M₁`,
/// or half the way to the nearest other face of `opposite` where that is less; `None` where it is
/// not proved to be one, or that face is too near to step short of.
///
/// # Errors
///
/// Those of the queries of the faces, loops, edges, vertices and curves, or cancellation.
fn crossed_cylinder_lens_witness(
    k: &Kernel,
    source: &Brep,
    f: FaceId,
    own: &Cylinder,
    opposite: &Brep,
) -> Result<Option<Point3>> {
    if face::loops(source, f, false, None)?.len() != 1 {
        return Ok(None);
    }
    let zone = source.tolerance().max(opposite.tolerance());
    let contact = contact_tol_3d(k).min(zone);
    let reach = xsect_tol_3d(k, SmallTopoType::NormalSize).min(2.0 * zone);
    if !(contact > 0.0 && reach > 0.0) {
        return Ok(None);
    }
    let mut candidates = Vec::new();
    for &g in opposite.face_list() {
        k.check_cancelled(OP_CROSSED_CYLINDER)?;
        let Some(wall) = cylinder(opposite, g)? else {
            continue;
        };
        let cross = own.axis.cross(wall.axis);
        let sin_theta = cross.length();
        if !sin_theta.is_finite() || sin_theta <= PARALLEL {
            continue;
        }
        let mut n = cross * (1.0 / sin_theta);
        let diff = wall.origin - own.origin;
        let mut distance = diff.dot(n);
        if distance < 0.0 {
            n = -n;
            distance = -distance;
        }
        let overlap = own.radius + wall.radius - distance;
        if !(distance > 0.0 && overlap > 0.0 && overlap <= 2.0 * reach) {
            continue;
        }
        let cos_own = 1.0 - (overlap + reach) / own.radius;
        let cos_wall = 1.0 - (overlap + reach) / wall.radius;
        if !(cos_own >= core::f64::consts::FRAC_1_SQRT_2
            && cos_wall >= core::f64::consts::FRAC_1_SQRT_2)
        {
            continue;
        }
        // The lens centre M₁ lies at distance >= sqrt(2 r₁ δ) from the crossing boundary on own;
        // requiring that past 2 * reach guarantees no face outside `wall` can contain M₁ within
        // `reach`.
        if (2.0 * own.radius * overlap).partial_cmp(&(4.0 * reach * reach))
            != Some(core::cmp::Ordering::Greater)
        {
            continue;
        }
        let c = own.axis.dot(wall.axis);
        let denom = 1.0 - c * c;
        if !(denom.is_finite() && denom > 0.0) {
            continue;
        }
        let t1 = diff.dot(own.axis - wall.axis * c) / denom;
        let s2 = -diff.dot(wall.axis - own.axis * c) / denom;
        if !(t1.is_finite() && s2.is_finite()) {
            continue;
        }
        let p1 = own.origin + own.axis * t1;
        let p2 = wall.origin + wall.axis * s2;
        let m1 = p1 + own.radius * n;
        let m2 = p2 - wall.radius * n;
        candidates.push((g, wall, overlap, n, p1, p2, m1, m2));
    }
    if candidates.is_empty() {
        return Ok(None);
    }
    let Some(hull) = lens_boundary_hull(k, source, f)? else {
        return Ok(None);
    };
    for (g, wall, overlap, n, p1, p2, m1, m2) in candidates {
        k.check_cancelled(OP_CROSSED_CYLINDER)?;
        let size = hull.iter().fold(
            own.origin
                .max_dimension()
                .max(wall.origin.max_dimension())
                .max(p1.max_dimension())
                .max(p2.max_dimension()),
            |m, p| m.max(p.max_dimension()),
        ) + own.radius.max(wall.radius);
        if within_contact_tol(overlap, contact, size) {
            continue;
        }
        let in_lens = hull.iter().all(|p| {
            let on_near_side = (*p - p1).dot(n) >= own.radius * core::f64::consts::FRAC_1_SQRT_2;
            let v = *p - p2;
            let rho = (v - v.dot(wall.axis) * wall.axis).length();
            let in_wall = rho <= wall.radius || within_contact_tol(rho - wall.radius, reach, size);
            on_near_side && in_wall
        });
        if !in_lens {
            continue;
        }
        let antipode = p1 - own.radius * n;
        if !points_in_face(k, source, f, &[m1], reach)?
            || points_in_face(k, source, f, &[antipode], reach)?
            || !points_in_face(k, opposite, g, &[m2], reach)?
        {
            continue;
        }
        // the checks above read `f` and `g` alone: a bore just inside `g` passes them all
        let step = (WITNESS_STEP * reach).min(0.5 * wall.radius);
        let Some(step) = step_short_of_other_faces(k, opposite, &wall, m1, step, size)? else {
            continue;
        };
        return Ok(Some(m1 + step * n));
    }
    Ok(None)
}

/// Certified convex-hull points enclosing every edge of face `f` (vertices, line endpoints, and
/// positive-weight rational Bézier control points of B-spline edges); `None` if any edge has an
/// unsupported curve kind or non-positive weight.
///
/// # Errors
///
/// Those of reading vertices, edges, curves, Bézier decomposition, or cancellation.
fn lens_boundary_hull(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Vec<Point3>>> {
    let mut points = Vec::new();
    for v in face4::vertices(b, f, None, false, None)? {
        points.push(vertex::point(b, v)?);
    }
    for e in face4::edges(b, f, None, false, None)? {
        k.check_cancelled(OP_CROSSED_CYLINDER)?;
        let data = b.edge(e)?;
        let Some(curve) = data.curve.as_ref() else {
            return Ok(None);
        };
        match curve.kind() {
            CurveKind::Line(_) => {
                for t in [0.0, 1.0] {
                    points.push(curve.evaluate_point(k, data.interval.evaluate(t))?);
                }
            }
            CurveKind::BSpline(spline) => {
                let Some(nurb) = spline.nurb.as_ref() else {
                    return Ok(None);
                };
                for segment in nurb.decompose_bez()? {
                    for c in segment.cpts() {
                        let w = if c.w == crate::nurbs::math::NOW {
                            1.0
                        } else {
                            c.w
                        };
                        if w.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
                            return Ok(None);
                        }
                        let pt = Point3::new(c.x / w, c.y / w, c.z / w);
                        if !(pt.x.is_finite() && pt.y.is_finite() && pt.z.is_finite()) {
                            return Ok(None);
                        }
                        points.push(pt);
                    }
                }
            }
            _ => return Ok(None),
        }
    }
    Ok((!points.is_empty()).then_some(points))
}

/// A plane face's plane: a point of it and its unit normal, on either side of the material;
/// `None` for a face on another surface.
///
/// # Errors
///
/// Those of reading the face.
fn plane(b: &Brep, f: FaceId) -> Result<Option<(Point3, Vec3)>> {
    let Some(SurfaceKind::Plane(plane)) = b.face(f)?.surface.as_ref().map(Surface::kind) else {
        return Ok(None);
    };
    let normal = plane.evaluate_normal();
    let length = normal.length();
    // (a NaN length is no direction)
    Ok((length > 0.0).then(|| (plane.position().origin(), normal * (1.0 / length))))
}

/// How many pieces an edge is cut into for [`edges_within`]: a tube round an eighth of an arc is
/// a sixty-fourth as thick as one round all of it.
const EDGE_PIECES: u32 = 8;

/// Whether every edge of a face is proved to lie where `within` holds. `within` is asked of the
/// two ends and the radius of tubes that hold the edges ([`Curve::piece_tube`]): it is to say
/// whether all of the tube is there. `false` where an edge has no such tube.
fn edges_within(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    within: impl Fn([Point3; 2], f64) -> bool,
) -> Result<bool> {
    for e in face4::edges(b, f, None, false, None)? {
        k.check_cancelled(OP_LIES_ALONG)?;
        let edge = b.edge(e)?;
        let Some(curve) = edge.curve.as_ref() else {
            return Ok(false);
        };
        let at = |i: u32| {
            edge.interval
                .evaluate(f64::from(i) / f64::from(EDGE_PIECES))
        };
        for i in 0..EDGE_PIECES {
            let Some((ends, rho)) = curve.piece_tube(at(i), at(i + 1))? else {
                return Ok(false);
            };
            if !within(ends, rho) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Whether one of two faces, a plane along a cylinder's axis and the cylinder, lies within `tol`
/// of the other's surface all over (not upstream, tangency-labs/solidcraft#41541). `None` for any
/// other two faces, and where the plane is farther than `tol` from the line of the cylinder
/// nearest it.
///
/// A plane a hair inside a bore of radius `r` stays within `tol` of its wall over a strip some
/// `sqrt(tol * r)` wide. The narrow piece of either face that the other cuts off there does lie
/// along the other; the rest of the two walls leaves the strip, and does not.
///
/// Proved from the edges alone. The distance from the axis is convex on the plane, so it is
/// largest at an edge, and it is nowhere less than the plane's own distance from the axis. How far
/// a point of the cylinder is along the plane's normal is the same all along a ruling, and every
/// ruling of the face meets an edge.
pub(crate) fn plane_lies_along_wall(
    k: &Kernel,
    a: (&Brep, FaceId),
    b: (&Brep, FaceId),
    tol: f64,
) -> Result<Option<bool>> {
    for (flat, round) in [(a, b), (b, a)] {
        let Some(wall) = cylinder(round.0, round.1)? else {
            continue;
        };
        let Some((at, normal)) = outward_plane(flat.0, flat.1)? else {
            continue;
        };
        if normal.dot(wall.axis).abs() > PARALLEL {
            return Ok(None);
        }
        let height = normal.dot(at - wall.origin);
        let (out, height) = if height < 0.0 {
            (-normal, -height)
        } else {
            (normal, height)
        };
        if (wall.radius - height).abs() > tol {
            return Ok(None);
        }
        let along_plane = |ends: [Point3; 2], rho: f64| {
            ends.iter()
                .all(|p| out.dot(*p - wall.origin) - rho >= height - tol)
        };
        let along_wall = |ends: [Point3; 2], rho: f64| {
            ends.iter()
                .all(|p| wall.off_axis(*p) + rho <= wall.radius + tol)
        };
        return Ok(Some(
            edges_within(k, round.0, round.1, along_plane)?
                || edges_within(k, flat.0, flat.1, along_wall)?,
        ));
    }
    Ok(None)
}

/// A plane face's plane: a point of it and its unit normal out of the material (the face
/// use's orientation applied); `None` for a face on another surface or without a face use.
///
/// # Errors
///
/// Those of reading the face and its face use.
fn outward_plane(b: &Brep, f: FaceId) -> Result<Option<(Point3, Vec3)>> {
    let Some((origin, normal)) = plane(b, f)? else {
        return Ok(None);
    };
    let Some(fu) = face::p2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let same =
        b.faceuse(fu)?.orientation == crate::nurbs::b_spline_surface_n_lib::p2::OrientType::Same;
    let sense = if same { 1.0 } else { -1.0 };
    Ok(Some((origin, normal * sense)))
}

/// Whether face `f` has material on one side and none on the other.
///
/// # Errors
///
/// Those of the face's and the regions' queries.
fn bounds_material(b: &Brep, f: FaceId) -> Result<bool> {
    let [Some(up), Some(down)] = face_side_regions(b, f)? else {
        return Ok(false);
    };
    Ok((b.region(up)?.is_void() == 0) != (b.region(down)?.is_void() == 0))
}

/// Where every edge of `edges` is a line whose ends lie within `reach` of the plane through `at`
/// with the unit normal `normal`: whether an end lies off that plane by more than rounding. `None`
/// for any other edges.
///
/// # Errors
///
/// Those of the queries of the edges and vertices.
fn lines_along(
    b: &Brep,
    edges: &[EdgeId],
    at: Point3,
    normal: Vec3,
    reach: f64,
) -> Result<Option<bool>> {
    let mut apart = false;
    for &e in edges {
        let line = matches!(
            b.edge(e)?.curve.as_ref().map(Curve::kind),
            Some(CurveKind::Line(_))
        );
        let (true, (Some(s), Some(z))) = (line, edge::start_end_vertices(b, e)?) else {
            return Ok(None);
        };
        for v in [s, z] {
            let p = b.vertex(v)?.point;
            let size = p.max_dimension().max(at.max_dimension());
            let off = (p - at).dot(normal).abs();
            if !within_contact_tol(off, reach, size) {
                return Ok(None);
            }
            apart |= !within_contact_tol(off, 0.0, size);
        }
    }
    Ok(Some(apart))
}

/// The face of `opposite`, one at its edge `mate`, that the plane face `f` of `source` touches
/// along a strip (the module's "Two plane faces touching along a strip"), and whether the two
/// bound their bodies on the same side: every edge of either face is related to an edge of the
/// other, and both lie within the intersection tolerance of each other's plane. Two that face
/// each other and that the coincidence rule reads as one surface are left to the sector, and so are
/// two on the same side that lie in one plane. `None` where there is none. `mated` gives the edge of
/// `opposite` that an edge of `source` is related to.
///
/// # Errors
///
/// Those of the queries of the faces, edges and vertices.
pub(crate) fn touching_strip(
    k: &Kernel,
    source: &Brep,
    f: FaceId,
    opposite: &Brep,
    mate: EdgeId,
    mated: impl Fn(EdgeId) -> Option<EdgeId>,
) -> Result<Option<(FaceId, bool)>> {
    let Some((origin, own)) = outward_plane(source, f)? else {
        return Ok(None);
    };
    let reach = xsect_tol_3d(k, SmallTopoType::NormalSize);
    let edges = face4::edges(source, f, None, false, None)?;
    for g in edge::faces(opposite, mate, None)? {
        let Some((at, normal)) = outward_plane(opposite, g)? else {
            continue;
        };
        // at an angle the sector does not decide at the edge
        let same_side = own.dot(normal) > 0.0;
        if own.cross(normal).length() > det::sin(SECTOR_CLEAR_ANGLE) {
            continue;
        }
        let theirs = face4::edges(opposite, g, None, false, None)?;
        if theirs.len() != edges.len()
            || !edges
                .iter()
                .all(|&e| mated(e).is_some_and(|m| theirs.contains(&m)))
        {
            continue;
        }
        let (Some(apart), Some(theirs_apart)) = (
            lines_along(source, &edges, at, normal, reach)?,
            lines_along(opposite, &theirs, origin, own, reach)?,
        ) else {
            continue;
        };
        let in_doubt = if same_side {
            apart || theirs_apart
        } else {
            faces_on_other_surfaces(k, source, f, opposite, g)?
        };
        if in_doubt && bounds_material(source, f)? && bounds_material(opposite, g)? {
            return Ok(Some((g, same_side)));
        }
    }
    Ok(None)
}

/// Whether the side of the plane face `f` of `a` is read at another common edge than `at`, one of
/// both bodies (the module's "Two planes that cross at another edge"): a plane face of `b` at
/// `at`'s edge of it crosses `f`, at an angle the sector's steps read as none
/// ([`LEAVING_TOGETHER_ANGLE`]), in a line that is one of the `common` edges
/// (each an edge of `a` and the edge of `b` related to it), where only plane faces meet, and `at`
/// lies farther off the other's plane than that line.
///
/// # Errors
///
/// Those of the queries of the faces, edges and vertices and of the edges' evaluation.
pub(crate) fn planes_cross_at_another_edge(
    k: &Kernel,
    a: &Brep,
    f: FaceId,
    b: &Brep,
    at: (EdgeId, EdgeId),
    common: [&[EdgeId]; 2],
) -> Result<bool> {
    let Some(own) = plane(a, f)? else {
        return Ok(false);
    };
    let contact = contact_tol_3d(k);
    // how far the farthest of an edge's ends and middle lies off the plane, and the size of its
    // coordinates
    let off = |brep: &Brep, e: EdgeId, (origin, normal): (Point3, Vec3)| -> Result<_> {
        let data = brep.edge(e)?;
        let Some(curve) = data.curve.as_ref() else {
            return Ok(None);
        };
        let (mut most, mut size) = (0.0_f64, origin.max_dimension());
        for s in [0.0, 0.5, 1.0] {
            let p = curve.evaluate_point(k, data.interval.evaluate(s))?;
            most = most.max((p - origin).dot(normal).abs());
            size = size.max(p.max_dimension());
        }
        Ok(Some((most, size)))
    };
    // the same for an edge of `a` and the one of `b` related to it, each off the other's plane
    let pair_off = |e: EdgeId, mate: EdgeId, other: (Point3, Vec3)| -> Result<_> {
        Ok(match (off(a, e, other)?, off(b, mate, own)?) {
            (Some(one), Some(two)) => Some((one.0.max(two.0), one.1.max(two.1))),
            _ => None,
        })
    };
    let all_planes = |brep: &Brep, e: EdgeId| -> Result<bool> {
        for face in edge::faces(brep, e, None)? {
            if plane(brep, face)?.is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    };
    let mut edges = None;
    for g in edge::faces(b, at.1, None)? {
        let Some(other) = plane(b, g)? else {
            continue;
        };
        let sine = own.1.cross(other.1).length();
        if sine <= PARALLEL || sine > det::sin(LEAVING_TOGETHER_ANGLE) {
            continue;
        }
        let Some((here, _)) = pair_off(at.0, at.1, other)? else {
            continue;
        };
        let edges: &Vec<EdgeId> = match &edges {
            Some(edges) => edges,
            None => edges.insert(face4::edges(a, f, None, false, None)?),
        };
        let theirs = face4::edges(b, g, None, false, None)?;
        for (&e, &mate) in common[0].iter().zip(common[1]) {
            let line = matches!(
                a.edge(e)?.curve.as_ref().map(Curve::kind),
                Some(CurveKind::Line(_))
            );
            if !line || !edges.contains(&e) || !theirs.contains(&mate) {
                continue;
            }
            if pair_off(e, mate, other)?.is_some_and(|(there, size)| {
                there < here && within_contact_tol(there, contact, size)
            }) && all_planes(a, e)?
                && all_planes(b, mate)?
                && faces_on_other_surfaces(k, a, f, b, g)?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether the line `crossing`, an edge of the plane face `f` of `a`, is an edge of the plane
/// face `g` of `b` too (its ends within `reach`), and both faces' planes run on past it in
/// another face of their body: the two faces' planes cross there inside a face each body had.
///
/// # Errors
///
/// Those of the queries of the faces, edges and vertices.
fn crosses_through(
    a: &Brep,
    f: FaceId,
    b: &Brep,
    g: FaceId,
    crossing: (Point3, Point3),
    reach: f64,
) -> Result<bool> {
    for (brep, face) in [(a, f), (b, g)] {
        let Some((_, normal)) = outward_plane(brep, face)? else {
            return Ok(false);
        };
        let mut runs_on = false;
        for e in face4::edges(brep, face, None, false, None)? {
            let (Some(s), Some(z)) = edge::start_end_vertices(brep, e)? else {
                continue;
            };
            let (s, z) = (brep.vertex(s)?.point, brep.vertex(z)?.point);
            let near = |p: Point3, q: Point3| p.distance(q) <= reach;
            let (start, end) = crossing;
            if !(near(s, start) && near(z, end) || near(s, end) && near(z, start)) {
                continue;
            }
            for next in edge::faces(brep, e, None)? {
                if next != face {
                    runs_on |= outward_plane(brep, next)?.is_some_and(|(_, n)| {
                        n.dot(normal) > 0.0 && n.cross(normal).length() <= PARALLEL
                    });
                }
            }
        }
        if !runs_on {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Where face `f` of `source` is a plane strip along a plane face of `opposite` that it crosses
/// at a small angle (the module's proof, "A plane crossing a plane at a small angle"): the point
/// whose class it takes, a hundred intersection tolerances off a point of the face (its
/// crossing's middle stepped into it) on the side of that face it lies; `None` where it is not
/// proved to be one, or that point does not classify into `f` and its foot into the face.
///
/// # Errors
///
/// Those of the queries of the faces, edges, vertices and the boxes.
fn plane_strip_witness(
    k: &Kernel,
    source: &Brep,
    f: FaceId,
    opposite: &Brep,
) -> Result<Option<Point3>> {
    let Some((_, own)) = outward_plane(source, f)? else {
        return Ok(None);
    };
    // the face's vertices, and its line edges' ends: every edge a line, so the face lies
    // within the hull of its vertices
    let mut vertices: Vec<Point3> = Vec::new();
    let mut lines: Vec<(Point3, Point3)> = Vec::new();
    for e in face4::edges(source, f, None, false, None)? {
        let data = source.edge(e)?;
        if !matches!(
            data.curve.as_ref().map(Curve::kind),
            Some(CurveKind::Line(_))
        ) {
            return Ok(None);
        }
        let (Some(s), Some(z)) = edge::start_end_vertices(source, e)? else {
            return Ok(None);
        };
        let (s, z) = (source.vertex(s)?.point, source.vertex(z)?.point);
        lines.push((s, z));
        vertices.extend([s, z]);
    }
    if lines.len() < 3 {
        return Ok(None);
    }
    let contact = contact_tol_3d(k);
    let reach = xsect_tol_3d(k, SmallTopoType::NormalSize);
    let size = vertices
        .iter()
        .fold(0.0_f64, |m, p| m.max(p.max_dimension()));
    let mut own_box = None;
    for &g in opposite.face_list() {
        // a parallel or a square plane, on whichever side its material is: told before the
        // sides are read, since most of the planes of two bodies are one of these
        let Some((_, unsided)) = plane(opposite, g)? else {
            continue;
        };
        if own.cross(unsided).length() <= PARALLEL || own.dot(unsided) == 0.0 {
            continue;
        }
        k.work_counters.add_strip_face_pair();
        let Some((origin, normal)) = outward_plane(opposite, g)? else {
            continue;
        };
        // the planes cross (parallel ones within the tolerance are coincident faces), and the
        // two faces bound their bodies on the same side: each body runs on into the other past
        // the strip, a real overlap; two faces facing each other are bodies touching along a
        // sliver within the tolerance (docs/booleans.md §5, near-coincident strips), which
        // stays a contact
        if own.dot(normal) <= 0.0 {
            continue;
        }
        let size = size.max(origin.max_dimension());
        let offset = |p: &Point3| (*p - origin).dot(normal);
        // every vertex within the intersection tolerance of the plane
        if !vertices
            .iter()
            .all(|p| within_contact_tol(offset(p).abs(), reach, size))
        {
            continue;
        }
        let offsets: Vec<f64> = vertices.iter().map(offset).collect();
        // an edge on the plane: the crossing (the longest, where the face has more)
        let Some((crossing, &(start, end))) = lines
            .iter()
            .enumerate()
            .filter(|(_, (s, z))| {
                within_contact_tol(offset(s).abs(), contact, size)
                    && within_contact_tol(offset(z).abs(), contact, size)
            })
            .max_by(|(_, a), (_, b)| a.0.distance(a.1).total_cmp(&b.0.distance(b.1)))
        else {
            continue;
        };
        // one side: the farthest vertex past the rounding, none on the other side past the
        // contact tolerance
        let far = offsets
            .iter()
            .copied()
            .fold(0.0_f64, |m, d| if d.abs() > m.abs() { d } else { m });
        if within_contact_tol(far.abs(), 0.0, size)
            || offsets
                .iter()
                .any(|d| d * far < 0.0 && !within_contact_tol(d.abs(), contact, size))
        {
            continue;
        }
        // the planes part across the two faces by more than the intersection tolerance: two
        // planes whose gap changes by less over both faces' box stand within the tolerance of
        // each other everywhere either face reaches, the coincident case of §5, not a crossing
        // (two ribs' sides drawn at the same angle from rounded points, 1.3e-7 rad apart over
        // 80 mm, are 1e-5 apart at most: taken for a strip, the ring's rib side took the class
        // of a point past the tube's and the union deleted it,
        // `a_rounded_tube_rib_root_joins_a_ring_with_the_same_ribs`)
        // (read only here: a box walks its whole face, and few faces have come this far)
        let bounds = crate::query::api_queries::face_bounding_box(k, opposite, g, false)?;
        let own_box = match own_box {
            Some(own_box) => own_box,
            None => *own_box.insert(crate::query::api_queries::face_bounding_box(
                k, source, f, false,
            )?),
        };
        let gap = own.cross(normal).length() * bounds.union(&own_box).size().length();
        // (a NaN gap is not proved to part)
        if gap.is_nan() || gap <= reach {
            continue;
        }
        // the strip lies along `g`: every vertex's foot within `g`'s box (the cheap test; the
        // witness's own foot is classified against `g` below)
        if !vertices
            .iter()
            .zip(&offsets)
            .all(|(p, d)| bounds.contains_point(*p - *d * normal, reach))
        {
            continue;
        }
        // the witness: from the crossing's middle, across it in the face's plane towards the
        // strip (the way the distance from `g`'s plane grows), half the way to the nearest
        // other edge that line meets; then a point of the face, whatever its outline (the
        // vertices' mean of a U-shaped or holed face can lie in its notch or hole)
        let side = if far > 0.0 { 1.0 } else { -1.0 };
        let along = end - start;
        let length = along.length();
        let across = normal - normal.dot(own) * own;
        let across = across - across.dot(along) * along / (length * length);
        let width = across.length();
        // (a NaN is no direction)
        if !(length > 0.0 && width > 0.0) {
            continue;
        }
        let (along, across) = (along / length, across * (side / width));
        let middle = start + 0.5 * (end - start);
        let mut depth = f64::INFINITY;
        for (i, &(s, z)) in lines.iter().enumerate() {
            let (xs, xz) = ((s - middle).dot(along), (z - middle).dot(along));
            if i == crossing || (xs <= 0.0) == (xz <= 0.0) {
                continue;
            }
            let (ys, yz) = ((s - middle).dot(across), (z - middle).dot(across));
            let y = ys + (yz - ys) * xs / (xs - xz);
            if y > 0.0 {
                depth = depth.min(y);
            }
        }
        if !depth.is_finite() {
            continue;
        }
        let inside = middle + (0.5 * depth) * across;
        // the point lies in the face and its foot in `g` (classified against their loops, not
        // their boxes), or the face is left to the radial sector
        let foot = inside - offset(&inside) * normal;
        if !points_in_face(k, source, f, &[inside], contact)?
            || !points_in_face(k, opposite, g, &[foot], contact)?
        {
            continue;
        }
        // the radial sector reads both faces as one surface at the strip's edges (two planes
        // this near parallel whose faces nowhere part by the coincidence tolerance): a strip
        // only where the planes cross at a line both bodies run on past in the same plane, as at an
        // edge the intersection made (a seam a body already had there passes too, and is taken
        // as before). Where a body ends or turns at that line, the pair is coincident
        // (docs/booleans.md §5), which the sector decides for both faces alike (two walls' ends
        // 2.5e-6 off each other's sides, #38927). A face with corners past the plane on both
        // sides has no crossing among its edges, and is classified as before.
        let one_sided = !offsets
            .iter()
            .any(|d| d * far < 0.0 && !within_contact_tol(d.abs(), 0.0, size));
        if one_sided
            && own.cross(normal).length() < PLANES_TOGETHER_ANGLE
            && !faces_on_other_surfaces(k, source, f, opposite, g)?
            && !crosses_through(source, f, opposite, g, (start, end), reach)?
        {
            continue;
        }
        return Ok(Some(inside + (side * WITNESS_STEP * reach) * normal));
    }
    Ok(None)
}

/// A circle about a wall's axis, in the half plane of the axis: its distance from the axis and
/// its height over the axis's origin, and a point of it.
#[derive(Clone, Copy)]
struct Ring {
    radius: f64,
    height: f64,
    point: Point3,
    /// An edge of the circle.
    edge: EdgeId,
}

/// The part of a surface of revolution between two circles about its axis: the circles, and
/// each face it is made of with its own two, in order from the first circle to the second.
struct Band {
    ends: [Ring; 2],
    faces: Vec<(FaceId, [Ring; 2])>,
}

/// A surface of revolution's meridian, its section in a half plane through the axis, with `x`
/// the distance from the axis and `z` the height over the axis's origin.
#[derive(Clone, Copy)]
enum Meridian {
    /// A cone's or a cylinder's side, or a plane square to the axis: a point of the line and
    /// its unit direction.
    Line {
        point: (f64, f64),
        along: (f64, f64),
    },
    /// A sphere's (centred on the axis) or a torus's: the centre and the radius; `torus` where
    /// the circle lies off the axis, so that a face between two of its circles may be either
    /// arc of the tube between them.
    Circle {
        centre: (f64, f64),
        radius: f64,
        torus: bool,
    },
}

impl Meridian {
    /// The distance of the point `(x, z)` of the half plane from the meridian.
    fn distance(&self, x: f64, z: f64) -> f64 {
        match *self {
            Self::Line { point, along } => {
                ((x - point.0) * along.1 - (z - point.1) * along.0).abs()
            }
            Self::Circle { centre, radius, .. } => {
                (det::hypot(x - centre.0, z - centre.1) - radius).abs()
            }
        }
    }

    /// How far the meridian's arc over the chord from `a` to `b` lies off the chord's middle,
    /// along `normal` (the chord's unit normal): zero for a line, the arc's sagitta for a circle,
    /// on the side away from its centre (the arc under a half turn); `None` where the chord is
    /// no shorter than the diameter, or the chord's middle lies within half the radius of the
    /// centre.
    fn offset(&self, a: (f64, f64), b: (f64, f64), normal: (f64, f64)) -> Option<f64> {
        let Self::Circle { centre, radius, .. } = *self else {
            return Some(0.0);
        };
        let half = 0.5 * det::hypot(b.0 - a.0, b.1 - a.1);
        let middle = (0.5 * (a.0 + b.0), 0.5 * (a.1 + b.1));
        let side = (middle.0 - centre.0) * normal.0 + (middle.1 - centre.1) * normal.1;
        // half² / (ρ + √(ρ² − half²)), the sagitta (a NaN one is none)
        let sagitta = half * half / (radius + (radius * radius - half * half).sqrt());
        (sagitta.is_finite() && side.abs() > 0.5 * radius).then(|| sagitta.copysign(side))
    }

    /// The middle of the meridian's arc between the circles `ends`, on their chord's bisector;
    /// `None` where [`Self::offset`] gives none.
    fn arc_middle(&self, [from, to]: &[Ring; 2]) -> Option<(f64, f64)> {
        let (a, b) = ((from.radius, from.height), (to.radius, to.height));
        let chord = det::hypot(b.0 - a.0, b.1 - a.1);
        let normal = (-(b.1 - a.1) / chord, (b.0 - a.0) / chord);
        let off = self.offset(a, b, normal)?;
        let x = 0.5 * (a.0 + b.0) + off * normal.0;
        let z = 0.5 * (a.1 + b.1) + off * normal.1;
        (x.is_finite() && z.is_finite()).then_some((x, z))
    }

    /// Whether both are one circle, to the rounding of two copies of one definition.
    fn same_circle(&self, other: &Self) -> bool {
        let (
            Self::Circle {
                centre: (x, z),
                radius: r,
                ..
            },
            Self::Circle { centre, radius, .. },
        ) = (*self, *other)
        else {
            return false;
        };
        det::hypot(x - centre.0, z - centre.1).max((r - radius).abs())
            <= PARALLEL * (1.0 + r + x.abs())
    }
}

/// Face `f`'s surface as a surface of revolution: the axis's origin and unit direction where
/// the surface fixes one (a cone, a cylinder or a torus), and its meridian about `about` (an
/// origin and a unit axis) where it is coaxial with it, read to the intersection tolerance
/// `reach`; `None` for a surface of another kind or not about that axis. With `about` `None`
/// the axis is the surface's own.
///
/// # Errors
///
/// Those of reading the face.
fn meridian(
    b: &Brep,
    f: FaceId,
    about: Option<(Point3, Vec3)>,
    reach: f64,
) -> Result<Option<(Point3, Vec3, Meridian)>> {
    let Some(kind) = b.face(f)?.surface.as_ref().map(Surface::kind) else {
        return Ok(None);
    };
    let own = match kind {
        SurfaceKind::Cone(c) => Some(*c.rev().position()),
        SurfaceKind::Torus(t) => Some(*t.base().position()),
        _ => None,
    };
    let (origin, axis) = match (about, own) {
        (Some(about), _) => about,
        (None, Some(own)) => (own.origin(), own.z_axis()),
        (None, None) => return Ok(None),
    };
    // the height of `p` over the axis's origin, where it lies on the axis
    let on_axis = |p: Point3| {
        let over = p - origin;
        let up = over.dot(axis);
        ((over - up * axis).length() <= reach).then_some(up)
    };
    let along_axis = |v: Vec3| axis.cross(v).length() <= PARALLEL;
    let meridian = match kind {
        SurfaceKind::Cone(c) => {
            let position = c.rev().position();
            let sense = position.z_axis().dot(axis).signum();
            on_axis(position.origin())
                .filter(|_| along_axis(position.z_axis()))
                .map(|up| {
                    let slope = sense * c.tan_semi_angle();
                    let length = det::hypot(slope, 1.0);
                    Meridian::Line {
                        point: (c.radius(0.0), up),
                        along: (slope / length, 1.0 / length),
                    }
                })
        }
        SurfaceKind::Plane(p) => {
            let normal = p.evaluate_normal();
            let length = normal.length();
            (length > 0.0 && along_axis(normal / length)).then(|| Meridian::Line {
                point: (0.0, (p.position().origin() - origin).dot(axis)),
                along: (1.0, 0.0),
            })
        }
        SurfaceKind::Sphere(s) => {
            on_axis(s.base().position().origin()).map(|up| Meridian::Circle {
                centre: (0.0, up),
                radius: s.radius(),
                torus: false,
            })
        }
        SurfaceKind::Torus(t) => {
            let position = t.base().position();
            on_axis(position.origin())
                .filter(|_| along_axis(position.z_axis()))
                .map(|up| Meridian::Circle {
                    centre: (t.major_radius(), up),
                    radius: t.minor_radius(),
                    torus: true,
                })
        }
        _ => None,
    };
    Ok(meridian.map(|m| (origin, axis, m)))
}

/// How far a circle lies from a wall about the same axis ([`coaxial_circle_gap`]).
pub(super) struct CircleGap {
    /// The distance all round, read from the two definitions as if about one axis.
    pub about: f64,
    /// The most a point of the circle lies off that place, where the two axes are a hair apart:
    /// the wall comes no nearer the circle than `about` less this.
    pub moved: f64,
    /// The size of the numbers the two are read from.
    pub size: f64,
}

/// The [`CircleGap`] between the circle of `radius` about `centre`, in the plane square to the
/// unit `axis`, and face `f`'s surface, where that is a cone, a cylinder, a sphere or a torus
/// about the same axis. `None` for any other surface.
///
/// # Errors
///
/// Those of reading the face.
pub(super) fn coaxial_circle_gap(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    (centre, axis, radius): (Point3, Vec3, f64),
) -> Result<Option<CircleGap>> {
    // the wall's middle, and its own axis where it has one
    let (middle, own) = match b.face(f)?.surface.as_ref().map(Surface::kind) {
        Some(SurfaceKind::Cone(c)) => {
            let position = c.rev().position();
            (position.origin(), Some(position.z_axis()))
        }
        Some(SurfaceKind::Torus(t)) => {
            let position = t.base().position();
            (position.origin(), Some(position.z_axis()))
        }
        Some(SurfaceKind::Sphere(s)) => (s.base().position().origin(), None),
        _ => return Ok(None),
    };
    let reach = xsect_tol_3d(k, SmallTopoType::NormalSize);
    let Some((_, _, wall)) = meridian(b, f, Some((centre, axis)), reach)? else {
        return Ok(None);
    };
    // A circle about the wall's axis at the same height lies one distance from the wall. This
    // one is that circle moved sideways to its own centre and leant to its own plane, and no
    // point of it moves further than the two together.
    let off = centre - middle;
    let moved = match own {
        Some(own) => own.cross(off).length() + radius * own.cross(axis).length(),
        None => axis.cross(off).length(),
    };
    let (across, along, round) = match wall {
        Meridian::Line { point, .. } => (point.0, point.1, 0.0),
        Meridian::Circle { centre, radius, .. } => (centre.0, centre.1, radius),
    };
    let size = centre.max_dimension().max(middle.max_dimension())
        + radius
        + across.abs()
        + along.abs()
        + round;
    Ok(Some(CircleGap {
        about: wall.distance(radius, 0.0),
        moved,
        size,
    }))
}

/// Where face `f` of `source` and a face of `opposite` are the two bands between the circles
/// two coaxial surfaces of revolution cross in (the module's proof): the point whose class `f`
/// takes, a hundred intersection tolerances off its middle, away from the other band, with the
/// region the other band's face bounds on that side ([`region_beside`]); `None` where they are
/// not proved to be.
///
/// # Errors
///
/// Those of the queries of the faces, edges, vertices and curves.
fn band_witness(k: &Kernel, source: &Brep, f: FaceId, opposite: &Brep) -> Result<Option<Witness>> {
    let reach = xsect_tol_3d(k, SmallTopoType::NormalSize);
    let contact = contact_tol_3d(k);
    let own_axis = meridian(source, f, None, reach)?;
    let own_straight = straight_meridian(source, f)?;
    for &g in opposite.face_list() {
        // two lines cross in one circle at most; told from the kinds of the surfaces first,
        // since nearly every pair of faces of two bodies is one of these
        if own_straight && straight_meridian(opposite, g)? {
            continue;
        }
        k.work_counters.add_strip_face_pair();
        // the axis is the first of the two faces' own (a cone's, a cylinder's or a torus's)
        let pair = match own_axis {
            Some((origin, axis, own)) => meridian(opposite, g, Some((origin, axis)), reach)?
                .map(|(_, _, other)| (origin, axis, own, other)),
            None => match meridian(opposite, g, None, reach)? {
                Some((origin, axis, other)) => meridian(source, f, Some((origin, axis)), reach)?
                    .map(|(_, _, own)| (origin, axis, own, other)),
                None => None,
            },
        };
        let Some((origin, axis, own, other)) = pair else {
            continue;
        };
        let about = (origin, axis);
        let ours = bands(k, source, f, about, &own)?;
        if ours.is_empty() {
            continue;
        }
        let others = bands(k, opposite, g, about, &other)?;
        for (mine, theirs) in ours.iter().flat_map(|m| others.iter().map(move |t| (m, t))) {
            // off which side of the band's chord the other band lies
            let Some((normal, side)) = apart(mine, &own, theirs, &other, reach) else {
                continue;
            };
            let Some((_, rings)) = mine.faces.iter().find(|(face, _)| *face == f) else {
                continue;
            };
            let [ring, _] = rings;
            let out = ring.point - origin;
            let out = (out - out.dot(axis) * axis) / ring.radius;
            let at = |(x, z): (f64, f64)| origin + x * out + z * axis;
            // a torus's face between two of its circles is either arc of the tube: each must be
            // the one over the chord, through the arc's middle
            let short = |m: &Meridian, b: &Brep, band: &Band| -> Result<bool> {
                if !matches!(m, Meridian::Circle { torus: true, .. }) {
                    return Ok(true);
                }
                for (face, rings) in &band.faces {
                    let Some(middle) = m.arc_middle(rings) else {
                        return Ok(false);
                    };
                    if !points_in_face(k, b, *face, &[at(middle)], contact)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            };
            if !short(&own, source, mine)? || !short(&other, opposite, theirs)? {
                continue;
            }
            let smallest = [own, other]
                .iter()
                .filter_map(|m| match m {
                    Meridian::Circle { radius, .. } => Some(*radius),
                    Meridian::Line { .. } => None,
                })
                .fold(f64::INFINITY, f64::min);
            let step = (WITNESS_STEP * reach).min(0.5 * smallest).copysign(side);
            let Some(middle) = own.arc_middle(rings) else {
                continue;
            };
            let witness = (middle.0 + step * normal.0, middle.1 + step * normal.1);
            // a band nearer the axis than the step has no witness on its own side of the axis
            if witness.0 <= 0.0 {
                continue;
            }
            let along = step * (normal.0 * out + normal.1 * axis);
            let beside = theirs
                .faces
                .iter()
                .find_map(|(face, rings)| Some((*face, other.arc_middle(rings)?)));
            let region = match beside {
                Some((face, foot)) => region_beside(k, opposite, face, at(foot), along)?,
                None => None,
            };
            return Ok(Some(Witness {
                point: at(witness),
                region,
            }));
        }
    }
    Ok(None)
}

/// Where face `f` of `source`, on the cylinder `own`, is the patch of its wall inside a wall of
/// `opposite` whose axis runs at an angle to its own (the module's proof, "Two walls crossing at
/// an angle"): the point whose class it takes, a hundred intersection tolerances inside that
/// wall on the common perpendicular of the axes, or half the way to the nearest other face of
/// `opposite` where that is less; `None` where it is not proved to be one, or that face is too
/// near to step short of. `None` too by every reading but [`ContactReading::CrossedStrips`],
/// which notes walls that cross so.
///
/// # Errors
///
/// Those of the queries of the faces, edges and curves, of the classification of the patches'
/// middles, and of [`step_short_of_other_faces`].
fn crossed_strip_witness(
    k: &Kernel,
    source: &Brep,
    f: FaceId,
    opposite: &Brep,
    own: &Cylinder,
) -> Result<Option<Point3>> {
    let contact = contact_tol_3d(k);
    let reach = xsect_tol_3d(k, SmallTopoType::NormalSize);
    for g in bp1::faces(opposite, None)? {
        let Some(wall) = cylinder(opposite, g)? else {
            continue;
        };
        let normal = own.axis.cross(wall.axis);
        let sine = normal.length();
        if sine.is_nan() || sine <= PARALLEL {
            continue;
        }
        let between = wall.origin - own.origin;
        let size = own.origin.max_dimension().max(wall.origin.max_dimension())
            + own.radius.max(wall.radius);
        // the common perpendicular's length and feet are read to the rounding over the sine:
        // well within the tolerance, or the axes are too near parallel to say how they pass
        if gamma(32) * size > 0.01 * reach * sine {
            continue;
        }
        let gap = between.dot(normal) / sine;
        let distance = gap.abs();
        let overlap = own.radius + wall.radius - distance;
        // (written so that a NaN overlap is no strip)
        if !(distance > 0.0 && overlap <= 2.0 * reach)
            || within_contact_tol(overlap, contact, size)
            || overlap + reach > 0.25 * own.radius
        {
            continue;
        }
        let readings = k.contact_readings();
        if readings.reading() != ContactReading::CrossedStrips {
            readings.note_crossed_strips();
            return Ok(None);
        }
        // every edge within the tolerance of the wall, by its hull
        let mut near = false;
        for e in face4::edges(source, f, None, false, None)? {
            let data = source.edge(e)?;
            let hull = data
                .curve
                .as_ref()
                .and_then(|c| c.piece_hull_points(&data.interval));
            near = hull.is_some_and(|hull| {
                hull.iter().all(|&(p, error)| {
                    let past = wall.off_axis(p) + 2.0 * error - wall.radius;
                    within_contact_tol(past, reach, size.max(p.max_dimension()))
                })
            });
            if !near {
                break;
            }
        }
        if !near {
            continue;
        }
        let towards = normal * (gap.signum() / sine);
        let square = sine * sine;
        let own_foot = own.origin + (between.cross(wall.axis).dot(normal) / square) * own.axis;
        let wall_foot = wall.origin + (between.cross(own.axis).dot(normal) / square) * wall.axis;
        let middle = own_foot + own.radius * towards;
        let other = wall_foot - wall.radius * towards;
        if !points_in_face(k, source, f, &[middle], contact)?
            || !points_in_face(k, opposite, g, &[other], contact)?
        {
            continue;
        }
        // the checks above read `f` and `g` alone: a bore just inside `g` passes them all
        let step = (WITNESS_STEP * reach).min(0.5 * wall.radius);
        let Some(step) = step_short_of_other_faces(k, opposite, &wall, middle, step, size)? else {
            continue;
        };
        return Ok(Some(middle + step * towards));
    }
    Ok(None)
}

/// How far a witness may step from `from`, a point within the tolerance of `wall` (a wall of
/// `b`), towards the wall's axis, `step` (at most half its radius) at most: no more than half the
/// distance from `from` to any other face of `b`, so the step crosses none of them and ends no
/// nearer to one than it is long. `None` where that is under the intersection tolerance, too near a
/// face to say which side of it the point is on. The faces on `wall`'s own cylinder (`wall`'s
/// face and the rest of the wall it was imprinted on) are not counted: the step runs away from
/// that cylinder, towards its axis. `size` is the largest coordinate, for the rounding.
///
/// # Errors
///
/// Those of reading the faces and their boxes; a cancellation of the distance bound.
fn step_short_of_other_faces(
    k: &Kernel,
    b: &Brep,
    wall: &Cylinder,
    from: Point3,
    step: f64,
    size: f64,
) -> Result<Option<f64>> {
    let reach = xsect_tol_3d(k, SmallTopoType::NormalSize);
    let mut step = step;
    for h in bp1::faces(b, None)? {
        let bounds = crate::query::api_queries::face_bounding_box(k, b, h, false)?;
        if !bounds.may_reach_point(from, 2.0 * step) {
            continue;
        }
        let round = cylinder(b, h)?;
        if round.is_some_and(|c| {
            c.axis.cross(wall.axis).length() <= PARALLEL
                && within_contact_tol(wall.off_axis(c.origin), 0.0, size)
                && within_contact_tol((c.radius - wall.radius).abs(), 0.0, size)
        }) {
            continue;
        }
        // the whole surface is no farther than the face; its closed form where it has one, as
        // the bound from the patches closes in only to about a thousandth of a radius
        let whole = match (round, b.face(h)?.surface.as_ref().map(Surface::kind)) {
            (Some(c), _) => Some((c.off_axis(from) - c.radius).abs()),
            (None, Some(SurfaceKind::Plane(plane))) => plane_distance_lower_bound(plane, from),
            (None, Some(SurfaceKind::Sphere(sphere))) => sphere_distance_lower_bound(
                sphere.base().position().origin(),
                sphere.radius(),
                from,
            ),
            _ => None,
        };
        let clear = match whole {
            Some(clear) => clear,
            None => match face_distance_lower_bound(k, b, h, from, 2.0 * step) {
                Ok(clear) => clear,
                Err(e) if e.is_cancelled() => return Err(e),
                // not proved clear of the face
                Err(_) => return Ok(None),
            },
        };
        if clear >= 2.0 * step {
            continue;
        }
        step = 0.5 * clear;
        // (a NaN step is none)
        if step.is_nan() || step < reach {
            return Ok(None);
        }
    }
    Ok(Some(step))
}

/// The region face `g` of `b` bounds on the side `along` points to, at `foot`, a point of its
/// surface; `None` where the kernel gives no normal there. Read from the face's own two sides:
/// a ray cast from a point a hair off a thin band can pass the band's edges within their
/// tolerance and meet nothing, and took a point inside a ring for one outside it (#29892).
///
/// # Errors
///
/// Those of the queries of the face, its surface and its two sides.
fn region_beside(
    k: &Kernel,
    b: &Brep,
    g: FaceId,
    foot: Point3,
    along: Vec3,
) -> Result<Option<RegionId>> {
    let Some(surface) = b.face(g)?.surface.as_ref() else {
        return Ok(None);
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let normal = surface
        .drop_point::<NoObject>(k, foot, &domain, &DropPointOptions::default())
        .and_then(|at| surface.evaluate_normal(k, at.result_uv, Side::Left, Side::Left));
    let towards = match normal {
        Ok(normal) => normal.dot(along),
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let [above, below] = face_side_regions(b, g)?;
    Ok(if towards > 0.0 {
        above
    } else if towards < 0.0 {
        below
    } else {
        None
    })
}

/// Where `mine`, on the meridian `own`, and `theirs`, on `other`, are the two bands between one
/// pair of circles (the module's proof): the unit normal of the circles' chord in the half
/// plane, and how far `mine`'s arc lies off `theirs` along it at the chord's middle, signed;
/// `None` where they are not proved to be.
fn apart(
    mine: &Band,
    own: &Meridian,
    theirs: &Band,
    other: &Meridian,
    reach: f64,
) -> Option<((f64, f64), f64)> {
    let ([low, high], [first, last]) = (mine.ends, theirs.ends);
    let (a, b) = ((low.radius, low.height), (high.radius, high.height));
    let chord = det::hypot(b.0 - a.0, b.1 - a.1);
    if chord.is_nan() || chord <= 0.0 {
        return None;
    }
    let normal = (-(b.1 - a.1) / chord, (b.0 - a.0) / chord);
    let side = own.offset(a, b, normal)? - other.offset(a, b, normal)?;
    let apart = side.abs();
    if apart.is_nan() || apart <= 0.0 || apart > 2.0 * reach {
        return None;
    }
    // the same circles, each on both surfaces: closer than the bands are apart between
    // them, or they are the rims of two faces that end beside each other
    let same =
        |a: &Ring, b: &Ring| det::hypot(a.radius - b.radius, a.height - b.height) <= 0.5 * apart;
    let on_both = |r: &Ring| {
        own.distance(r.radius, r.height) <= 0.5 * apart
            && other.distance(r.radius, r.height) <= 0.5 * apart
    };
    let matched =
        (same(&low, &first) && same(&high, &last)) || (same(&low, &last) && same(&high, &first));
    // a circle that parts a band in two faces lies between its ends
    let between = |band: &Band| {
        band.faces.iter().flat_map(|(_, rings)| rings).all(|r| {
            let along = (r.radius - a.0) * normal.1 - (r.height - a.1) * normal.0;
            (-0.5 * apart..=chord + 0.5 * apart).contains(&along)
        })
    };
    (matched && on_both(&low) && on_both(&high) && between(mine) && between(theirs))
        .then_some((normal, side))
}

/// The bands of `b` about `about` (an origin and a unit axis) that face `f`, on the meridian
/// `own`, is or is part of: `f` alone, and `f` with the face on the same sphere or torus over
/// either of its two circles, as a torus's own seam circle parts a band. None where `f` is not
/// the whole of its surface between two such circles.
///
/// # Errors
///
/// Those of the queries of the faces, edges, vertices and curves.
fn bands(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    about: (Point3, Vec3),
    own: &Meridian,
) -> Result<Vec<Band>> {
    let reach = xsect_tol_3d(k, SmallTopoType::NormalSize);
    let Some(ends) = rings(k, b, f, about.0, about.1)? else {
        return Ok(Vec::new());
    };
    let mut bands = vec![Band {
        ends,
        faces: vec![(f, ends)],
    }];
    if matches!(own, Meridian::Line { .. }) {
        return Ok(bands);
    }
    let [low, high] = ends;
    for (shared, end) in [(low, high), (high, low)] {
        for g in edge::faces(b, shared.edge, None)? {
            let on_own = meridian(b, g, Some(about), reach)?;
            if g == f || !on_own.is_some_and(|(_, _, m)| m.same_circle(own)) {
                continue;
            }
            let Some([p, q]) = rings(k, b, g, about.0, about.1)? else {
                continue;
            };
            let off = |r: &Ring| det::hypot(r.radius - shared.radius, r.height - shared.height);
            let far = if off(&p) <= off(&q) { q } else { p };
            bands.push(Band {
                ends: [end, far],
                faces: vec![(f, [end, shared]), (g, [shared, far])],
            });
        }
    }
    Ok(bands)
}

/// The two circles about `axis` through `centre` that bound face `f`, the lower first, where
/// its edges are those, each closed (one edge, or arcs that meet end to end all round), and at
/// most one edge from one to the other, a seam; `None` otherwise.
///
/// # Errors
///
/// Those of the queries of the face's edges, their vertices and curves.
fn rings(k: &Kernel, b: &Brep, f: FaceId, centre: Point3, axis: Vec3) -> Result<Option<[Ring; 2]>> {
    let reach = xsect_tol_3d(k, SmallTopoType::NormalSize);
    let mut found: Vec<(Ring, Vec<VertexId>)> = Vec::new();
    let mut seams = Vec::new();
    for e in face4::edges(b, f, None, false, None)? {
        let (Some(s), Some(z)) = edge::start_end_vertices(b, e)? else {
            return Ok(None);
        };
        let data = b.edge(e)?;
        let Some(curve) = data.curve.as_ref() else {
            return Ok(None);
        };
        let ring = match curve.kind() {
            CurveKind::Ellipse(c) if c.is_circle() => {
                let off = c.position().origin() - centre;
                let height = off.dot(axis);
                let about = axis.cross(c.position().z_axis()).length() <= PARALLEL
                    && (off - height * axis).length() <= reach;
                about.then_some((c.x_radius(), height))
            }
            _ => None,
        };
        let Some((radius, height)) = ring else {
            seams.push([s, z]);
            continue;
        };
        let point = curve.evaluate_point(k, data.interval.evaluate(0.5))?;
        match found
            .iter_mut()
            .find(|(r, _)| det::hypot(r.radius - radius, r.height - height) <= reach)
        {
            Some((_, ends)) => ends.extend([s, z]),
            None => found.push((
                Ring {
                    radius,
                    height,
                    point,
                    edge: e,
                },
                vec![s, z],
            )),
        }
    }
    found.sort_by(|a, b| a.0.height.total_cmp(&b.0.height));
    let [(low, low_ends), (high, high_ends)] = found.as_slice() else {
        return Ok(None);
    };
    let closed = |ends: &[VertexId]| {
        ends.iter()
            .all(|v| ends.iter().filter(|w| *w == v).count() == 2)
    };
    let across = |[s, z]: &[VertexId; 2]| {
        (low_ends.contains(s) && high_ends.contains(z))
            || (low_ends.contains(z) && high_ends.contains(s))
    };
    let whole = closed(low_ends)
        && closed(high_ends)
        && seams.len() <= 1
        && seams.iter().all(across)
        && low.radius > 0.0
        && high.radius > 0.0;
    Ok(whole.then_some([*low, *high]))
}

/// Face `f`'s cylinder, where its surface is one (a cone of zero half angle) of a positive,
/// finite radius; `None` otherwise.
///
/// # Errors
///
/// Those of reading the face.
fn cylinder(b: &Brep, f: FaceId) -> Result<Option<Cylinder>> {
    let Some(SurfaceKind::Cone(cone)) = b.face(f)?.surface.as_ref().map(Surface::kind) else {
        return Ok(None);
    };
    if !cone.is_cylinder() {
        return Ok(None);
    }
    let position = *cone.rev().position();
    let radius = cone.radius(0.0);
    Ok((radius.is_finite() && radius > 0.0).then_some(Cylinder {
        origin: position.origin(),
        axis: position.z_axis(),
        radius,
    }))
}

/// Whether face `f`'s surface can only have a [`Meridian::Line`]: a plane, a cone or a cylinder.
///
/// # Errors
///
/// Those of reading the face.
fn straight_meridian(b: &Brep, f: FaceId) -> Result<bool> {
    Ok(matches!(
        b.face(f)?.surface.as_ref().map(Surface::kind),
        Some(SurfaceKind::Plane(_) | SurfaceKind::Cone(_))
    ))
}

/// The curve endpoints and middles of face `f`'s edges, the endpoint pairs of its rulings, and
/// the midpoints of its cross-section arcs, where every edge is a ruling of `own` (a line along
/// its axis) or a cross section of it (a circle on it), and there is at least one ruling and one
/// cross-section arc; `None` otherwise.
///
/// The edge curves' own endpoints are evaluated rather than the vertex points, because an
/// imprinted vertex shared with a neighbouring cylinder's seam can stand off `own`'s surface
/// within its vertex tolerance even though the edge curve lies exactly on `own`.
///
/// # Errors
///
/// Those of the queries of the face's edges and curves.
fn boundary(k: &Kernel, b: &Brep, f: FaceId, own: &Cylinder) -> Result<Option<Boundary>> {
    boundary_within(k, b, f, own, 0.0)
}

/// [`boundary`], with edges that lie up to `off` from `own` too, where that is more than their
/// own tolerance allows: an edge imprinted from another operand lies within the intersection
/// tolerance of the face it was drawn on.
///
/// # Errors
///
/// Those of [`boundary`].
fn boundary_within(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    own: &Cylinder,
    off: f64,
) -> Result<Option<Boundary>> {
    let mut out = Boundary {
        points: Vec::new(),
        rulings: Vec::new(),
        arc_middles: Vec::new(),
    };
    let contact = contact_tol_3d(k);
    for e in face4::edges(b, f, None, false, None)? {
        k.check_cancelled("boolean::wall_strips::boundary")?;
        let data = b.edge(e)?;
        let Some(curve) = data.curve.as_ref() else {
            return Ok(None);
        };
        let c0 = curve.evaluate_point(k, data.interval.min())?;
        let c1 = curve.evaluate_point(k, data.interval.max())?;
        let middle = curve.evaluate_point(k, data.interval.evaluate(0.5))?;
        let on_tol = (PARALLEL * own.radius)
            .max(contact.min(data.tolerance))
            .max(off);
        let on = |p: Point3| (own.off_axis(p) - own.radius).abs() <= on_tol;
        match curve.kind() {
            CurveKind::Line(_) => {
                let along = c1 - c0;
                let length = along.length();
                if length.is_nan()
                    || length <= 0.0
                    || along.cross(own.axis).length() > PARALLEL * length
                    || !(on(c0) && on(c1))
                {
                    return Ok(None);
                }
                out.rulings.push([c0, c1]);
            }
            CurveKind::Ellipse(ellipse) if ellipse.is_circle() => {
                // a circle on the cylinder is a cross section of it
                if ellipse.position().z_axis().cross(own.axis).length() > PARALLEL
                    || !(on(c0) && on(c1) && on(middle))
                {
                    return Ok(None);
                }
                out.arc_middles.push(middle);
            }
            _ => return Ok(None),
        }
        out.points.extend([c0, c1, middle]);
    }
    Ok((!out.rulings.is_empty() && !out.arc_middles.is_empty()).then_some(out))
}

/// The lowest and highest heights along `wall`'s axis of face `g`'s vertices; `None` for a
/// face without vertices.
///
/// # Errors
///
/// Those of the queries of the face's edges and vertices.
fn vertex_heights(b: &Brep, g: FaceId, wall: &Cylinder) -> Result<Option<(f64, f64)>> {
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for e in face4::edges(b, g, None, false, None)? {
        let (s, z) = edge::start_end_vertices(b, e)?;
        for v in [s, z].into_iter().flatten() {
            let h = wall.height(b.vertex(v)?.point);
            low = low.min(h);
            high = high.max(h);
        }
    }
    Ok((low.is_finite() && high.is_finite()).then_some((low, high)))
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::*;
    use crate::boolean::api_brep::{
        boolean, boolean_difference, boolean_intersection, boolean_union,
    };
    use crate::geom::a_object::BooleanOperation;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::primitive::api_primitives as api;
    use crate::primitive::api_primitives::create_cylinder;
    use crate::topology::brep::mirror::transform_matrix;
    use crate::topology::brep::p1 as bp1;
    use crate::topology::brep::p2::is_manifold_solid;
    use crate::topology::brep::validation::{check_brep, CheckLevel};

    #[test]
    fn skew_cylinders_overlapping_within_intersection_tolerance_boolean_cleanly() {
        let mut k = Kernel::default();
        let r = 5000.0;
        let h = 25_000.0;
        let overlap = 1.5e-5;
        let (c, s) = (det::cos(0.6131), det::sin(0.6131));

        // Rotate seam off the crossing line (0.6131 rad about each cylinder's axis).
        let rot_z = [
            [c, s, 0.0, 0.0],
            [-s, c, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        // Map +Z -> +Y while rotating the seam by 0.6131 rad about +Y.
        let rot_y = [
            [c, 0.0, -s, 0.0],
            [-s, 0.0, -c, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [2.0 * r - overlap, -0.5 * h, 0.5 * h, 1.0],
        ];

        for (op, expected_faces) in [
            (BooleanOperation::Union, 6),
            (BooleanOperation::Difference, 4),
            (BooleanOperation::Intersection, 2),
        ] {
            let mut a = create_cylinder(&mut k, Point3::ZERO, r, h).unwrap();
            transform_matrix(&mut k, &mut a, &rot_z, true).unwrap();
            let mut b = create_cylinder(&mut k, Point3::ZERO, r, h).unwrap();
            transform_matrix(&mut k, &mut b, &rot_y, true).unwrap();
            assert!(is_manifold_solid(&a).unwrap());
            assert!(is_manifold_solid(&b).unwrap());

            let mut res = boolean(&mut k, a, b, op).unwrap().result;
            assert!(
                is_manifold_solid(&res).unwrap(),
                "{op:?} result is not a manifold solid"
            );
            assert_eq!(bp1::faces(&res, None).unwrap().len(), expected_faces);
            assert!(check_brep(&mut k, &mut res, CheckLevel::Level2)
                .unwrap()
                .is_valid());
        }
    }

    #[test]
    fn wall_strip_holes_at_2e_5_overlap_succeed_far_from_origin() {
        let make_cyl = |k: &mut Kernel, base: Point3, rad: f64, ht: f64, rot: f64| {
            let mut c = create_cylinder(k, Point3::new(0.0, 0.0, 0.0), rad, ht).unwrap();
            let (c_ang, s_ang) = (det::cos(rot), det::sin(rot));
            let place = Axis2Placement::new(
                base,
                Vec3::new(c_ang, s_ang, 0.0),
                Vec3::new(-s_ang, c_ang, 0.0),
            );
            crate::topology::brep::p5::transform(k, &mut c, &place, None, false).unwrap();
            c
        };

        // 1. lin10k_seam0 (c+b)+s — previously failed with 4x Bad Gap (1.9999999e-5) + non-manifold
        for rot in [0.0, 0.6131] {
            for corner in [
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(10_000.0, -20_000.0, 5_000.0),
                Point3::new(100_000.0, -200_000.0, 50_000.0),
            ] {
                let mut k = Kernel::default();
                let mut body = api::create_box(&mut k, corner, 120.0, 40.0, 10.0).unwrap();
                let base0 = Vec3::new(44.00004, 20.0, 0.0);
                let step = Vec3::new(7.99998, 0.0, 0.0);
                for i in 0u32..5 {
                    let pos = if i == 1 {
                        corner + base0 + step
                    } else {
                        corner + base0 + f64::from(i) * step
                    };
                    let h = make_cyl(&mut k, pos, 4.0, 10.0, rot);
                    body = boolean_difference(&mut k, body, h).unwrap();
                    let check = check_brep(&mut k, &mut body, CheckLevel::Level2).unwrap();
                    assert!(
                        check.is_valid(),
                        "lin rot={rot} corner={corner:?} i={i}: {:?}",
                        check.lines()
                    );
                    assert!(
                        crate::topology::brep::is_outward_touching_solids(&mut k, &mut body)
                            .unwrap(),
                        "lin rot={rot} corner={corner:?} i={i}: not manifold"
                    );
                }
            }
        }

        // 2. circ 0, 1k, 100k with both seam=0 and seam=0.6131 (all 6 holes)
        for rot in [0.0, 0.6131] {
            for center in [
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1_000.0, -2_000.0, 500.0),
                Point3::new(100_000.0, -200_000.0, 50_000.0),
            ] {
                let mut k = Kernel::default();
                let mut body = make_cyl(&mut k, center, 0.4, 0.1, rot);
                for i in 0u32..6 {
                    let ang = f64::from(i) * PI / 3.0;
                    let p = Point3::new(
                        center.x + 0.09998 * det::cos(ang),
                        center.y + 0.09998 * det::sin(ang),
                        center.z,
                    );
                    let hole = make_cyl(&mut k, p, 0.05, 0.1, rot);
                    body = boolean_difference(&mut k, body, hole).unwrap();
                    let check = check_brep(&mut k, &mut body, CheckLevel::Level2).unwrap();
                    assert!(
                        check.is_valid(),
                        "circ rot={rot} center={center:?} i={i}: {:?}",
                        check.lines()
                    );
                    assert!(
                        crate::topology::brep::is_outward_touching_solids(&mut k, &mut body)
                            .unwrap(),
                        "circ rot={rot} center={center:?} i={i}: not manifold"
                    );
                }
            }
        }

        // 3. Direct cylinder-cylinder union, difference, intersection at 2e-5 and 3e-5 overlap
        for delta in [2.0e-5, 3.0e-5] {
            for rot in [0.0, 0.6131] {
                let base = Point3::new(100_000.0, -200_000.0, 50_000.0);
                let step = Vec3::new(8.0 - delta, 0.0, 0.0);
                for op in ["union", "diff", "inter"] {
                    let mut k = Kernel::default();
                    let a = make_cyl(&mut k, base, 4.0, 10.0, rot);
                    let b = make_cyl(&mut k, base + step, 4.0, 10.0, rot);
                    let mut out = match op {
                        "union" => boolean_union(&mut k, a, b),
                        "diff" => boolean_difference(&mut k, a, b),
                        _ => boolean_intersection(&mut k, a, b),
                    }
                    .unwrap();
                    let check = check_brep(&mut k, &mut out, CheckLevel::Level2).unwrap();
                    assert!(
                        check.is_valid(),
                        "direct {op} delta={delta:e} rot={rot}: {:?}",
                        check.lines()
                    );
                    assert!(
                        crate::topology::brep::is_outward_touching_solids(&mut k, &mut out)
                            .unwrap(),
                        "direct {op} delta={delta:e} rot={rot}: not manifold"
                    );
                }
            }
        }
    }
}
