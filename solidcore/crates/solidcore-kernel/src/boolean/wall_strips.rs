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
//! **A ball centred on a cone's axis** ([`band_witness`], #29896). A sphere centred on the axis
//! of a cone or a cylinder, whose radius `R` is a hair `δ` more than its centre's distance from
//! the wall, crosses the wall in two circles about the axis, and between them each surface lies
//! within `δ` of the other along a band all round. Every point of a band's edges lies on the
//! other operand's boundary, as a strip's does. The proof is of the whole bands: `f` and the
//! other operand's face `g` must each have just the same two circles for edges, each closed, and
//! at most a seam from one to the other. A face is connected and crosses no edge of its own, so
//! each is all of its surface between the circles. In a plane through the axis the cone's band
//! is the chord of the two circles' points and the sphere's the arc over it (the one that meets
//! no pole), so the farthest the two lie apart is the arc's sagitta, `δ = R − √(R² − c²/4)` for
//! a chord `c`, and neither lies nearer the sphere's centre than the chord's middle. `δ` must be
//! within twice the intersection tolerance: the points the radial sector steps to at a crossing
//! circle are read to the tolerance of both surfaces. The circles must be the same, and on
//! both surfaces, to half of `δ`: a sphere's rim beside a bore's, 1.5e-5 from it, with the
//! circle the two cross in 2e-5 above, bounds two such bands that share one circle and do not
//! bulge past each other. The witness lies off the band's middle on the side away from `g`:
//! towards the sphere's centre from the cone, away from it from the sphere.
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
//! rad apart, which taken for strips lost the ring's rib side from a union). And the two faces
//! must bound their bodies on the same side (outward normals within a quarter turn): each body
//! then runs on into the other
//! past the strip, as the block's top runs into the box. Two faces facing each other are two
//! bodies touching along a sliver within the tolerance (two cubes, one turned a few degrees,
//! whose faces stay within the tolerance across a strip), which stays a contact: their overlap
//! is under the tolerance everywhere.
//!
//! | Rust | What |
//! |------|------|
//! | [`strip_witness`] | where a face is such a strip or band of a wall of the other operand, the point whose class it takes |
//!
//! Deviations: not upstream. Two cylinders only from outside each other (two bosses, two holes
//! or a boss and a hole crossing by a hair, not one cylinder inside another); a cone only with a
//! sphere centred on its axis, and only bands all round (not one a plane cuts through); two
//! planes only where every edge of the strip is a line.

use crate::boolean::merge::p4::points_in_face;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::tol::{contact_tol_3d, within_contact_tol, xsect_tol_3d, SmallTopoType};
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as bp1;
use crate::topology::face::p4 as face4;
use crate::topology::{edge, Brep, FaceId, VertexId};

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
fn has_solid_region(b: &Brep) -> Result<bool> {
    let infinite = b.infinite_region();
    for r in bp1::regions(b, None)? {
        if Some(r) != infinite && b.region(r)?.is_void() == 0 {
            return Ok(true);
        }
    }
    Ok(false)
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
) -> Result<Option<Point3>> {
    if !has_solid_region(opposite)? {
        return Ok(None);
    }
    if let Some(witness) = band_witness(k, source, f, opposite)? {
        return Ok(Some(witness));
    }
    if let Some(witness) = plane_strip_witness(k, source, f, opposite)? {
        return Ok(Some(witness));
    }
    let Some(own) = cylinder(source, f)? else {
        return Ok(None);
    };
    let contact = contact_tol_3d(k);
    let reach = xsect_tol_3d(k, SmallTopoType::NormalSize);
    // the candidate walls first, from the surfaces alone (a face of another kind, or a wall
    // not parallel, or not crossing within twice the intersection tolerance, costs no edge
    // evaluation); the band is read exactly below
    let mut walls = Vec::new();
    for g in bp1::faces(opposite, None)? {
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
        return Ok(None);
    }
    let Some(boundary) = boundary(k, source, f, &own)? else {
        return Ok(None);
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
        return Ok(Some(middle + (own.radius + step) * towards));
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
    let Some(SurfaceKind::Plane(plane)) = b.face(f)?.surface.as_ref().map(Surface::kind) else {
        return Ok(None);
    };
    let Some(fu) = crate::topology::face::p2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let normal = plane.evaluate_normal();
    let length = normal.length();
    if length.is_nan() || length <= 0.0 {
        return Ok(None);
    }
    let same =
        b.faceuse(fu)?.orientation == crate::nurbs::b_spline_surface_n_lib::p2::OrientType::Same;
    let sense = if same { 1.0 } else { -1.0 };
    Ok(Some((plane.position().origin(), normal * (sense / length))))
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
    let own_box = crate::query::api_queries::face_bounding_box(k, source, f, false)?;
    for g in bp1::faces(opposite, None)? {
        let Some((origin, normal)) = outward_plane(opposite, g)? else {
            continue;
        };
        // the planes cross (parallel ones within the tolerance are coincident faces), and the
        // two faces bound their bodies on the same side: each body runs on into the other past
        // the strip, a real overlap; two faces facing each other are bodies touching along a
        // sliver within the tolerance (docs/booleans.md §5, near-coincident strips), which
        // stays a contact
        if own.cross(normal).length() <= PARALLEL || own.dot(normal) <= 0.0 {
            continue;
        }
        // the planes part across the two faces by more than the intersection tolerance: two
        // planes whose gap changes by less over both faces' box stand within the tolerance of
        // each other everywhere either face reaches, the coincident case of §5, not a crossing
        // (two ribs' sides drawn at the same angle from rounded points, 1.3e-7 rad apart over
        // 80 mm, are 1e-5 apart at most: taken for a strip, the ring's rib side took the class
        // of a point past the tube's and the union deleted it,
        // `a_rounded_tube_rib_root_joins_a_ring_with_the_same_ribs`)
        let bounds = crate::query::api_queries::face_bounding_box(k, opposite, g, false)?;
        let gap = own.cross(normal).length() * bounds.union(&own_box).size().length();
        // (a NaN gap is not proved to part)
        if gap.is_nan() || gap <= reach {
            continue;
        }
        let size = size.max(origin.max_dimension());
        let offset = |p: &Point3| (*p - origin).dot(normal);
        let offsets: Vec<f64> = vertices.iter().map(offset).collect();
        // every vertex within the intersection tolerance of the plane
        if !offsets
            .iter()
            .all(|d| within_contact_tol(d.abs(), reach, size))
        {
            continue;
        }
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
        return Ok(Some(inside + (side * WITNESS_STEP * reach) * normal));
    }
    Ok(None)
}

/// A circle about a wall's axis, in the half plane of the axis: its distance from the axis and
/// its height over the sphere's centre, and a point of it.
#[derive(Clone, Copy)]
struct Ring {
    radius: f64,
    height: f64,
    point: Point3,
}

/// Where face `f` of `source` and a face of `opposite` are the two bands between the circles a
/// cone and a sphere centred on its axis cross in (the module's proof): the point whose class
/// `f` takes, a hundred intersection tolerances off its middle, away from the other band;
/// `None` where they are not proved to be.
///
/// # Errors
///
/// Those of the queries of the faces, edges, vertices and curves.
fn band_witness(k: &Kernel, source: &Brep, f: FaceId, opposite: &Brep) -> Result<Option<Point3>> {
    let reach = xsect_tol_3d(k, SmallTopoType::NormalSize);
    let Some(own) = source.face(f)?.surface.as_ref().map(Surface::kind) else {
        return Ok(None);
    };
    for g in bp1::faces(opposite, None)? {
        let wall = opposite.face(g)?.surface.as_ref().map(Surface::kind);
        let (cone, sphere, towards) = match (own, wall) {
            (SurfaceKind::Cone(c), Some(SurfaceKind::Sphere(s))) => (c, s, -1.0),
            (SurfaceKind::Sphere(s), Some(SurfaceKind::Cone(c))) => (c, s, 1.0),
            _ => continue,
        };
        let (position, radius) = (cone.rev().position(), sphere.radius());
        let (axis, centre) = (position.z_axis(), sphere.base().position().origin());
        let over = centre - position.origin();
        let up = over.dot(axis);
        if (over - up * axis).length() > reach {
            continue;
        }
        let Some([low, high]) = rings(k, source, f, centre, axis)? else {
            continue;
        };
        let Some(others) = rings(k, opposite, g, centre, axis)? else {
            continue;
        };
        let half = 0.5 * det::hypot(low.radius - high.radius, low.height - high.height);
        let middle = (
            0.5 * (low.radius + high.radius),
            0.5 * (low.height + high.height),
        );
        let length = det::hypot(middle.0, middle.1);
        // half² / (R + √(R² − half²)), the sagitta
        let apart = half * half / (radius + (radius * radius - half * half).sqrt());
        // (a NaN sagitta is none)
        if apart.is_nan() || apart > 2.0 * reach || length <= 0.5 * radius {
            continue;
        }
        // the same circles, each on both surfaces: closer than the bands are apart between
        // them, or they are the rims of two faces that end beside each other
        let same = |a: &Ring, b: &Ring| {
            det::hypot(a.radius - b.radius, a.height - b.height) <= 0.5 * apart
        };
        let on_both = |r: &Ring| {
            (det::hypot(r.radius, r.height) - radius).abs() <= 0.5 * apart
                && (cone.radius(up + r.height) - r.radius).abs() <= 0.5 * apart
        };
        if !(same(&low, &others[0]) && same(&high, &others[1]) && on_both(&low) && on_both(&high)) {
            continue;
        }
        let from = if towards > 0.0 { radius } else { length };
        let to = from + towards * (WITNESS_STEP * reach).min(0.5 * radius);
        let out = low.point - centre;
        let out = (out - out.dot(axis) * axis) / low.radius;
        return Ok(Some(
            centre + (to * middle.0 / length) * out + (to * middle.1 / length) * axis,
        ));
    }
    Ok(None)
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
        let on_tol = (PARALLEL * own.radius).max(contact.min(data.tolerance));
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

    use crate::boolean::api_brep::{boolean_difference, boolean_intersection, boolean_union};
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::kernel::Kernel;
    use crate::math::{det, Point3, Vec3};
    use crate::primitive::api_primitives as api;
    use crate::topology::brep::validation::{check_brep, CheckLevel};

    #[test]
    fn wall_strip_holes_at_2e_5_overlap_succeed_far_from_origin() {
        let make_cyl = |k: &mut Kernel, base: Point3, rad: f64, ht: f64, rot: f64| {
            let mut c = api::create_cylinder(k, Point3::new(0.0, 0.0, 0.0), rad, ht).unwrap();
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
