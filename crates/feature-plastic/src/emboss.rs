//! Radial embossing of profiles wrapped round cylindrical walls, outside or inside (a bore, where
//! raised is towards the axis), built on the body's schema 4 record: the wall's face
//! loses the profiles' footprints, and each profile adds its walls and its raised or sunk cap
//! (the wall's cylinder at the new radius). A segment along the axis or round the wall keeps an
//! exact line or arc and a planar wall, unless the wall's form, as read, runs on arcs other than
//! a quarter turn (as an extruded sketch arc's often does): then it is fitted, as any other
//! segment (a curve, a diagonal) always is: cubic B-spline edges and a ruled spline wall within
//! a quarter of the body's tolerance of the true wrap, with fitted pcurves on the wall's and the
//! cap's forms (the record's pcurve routine makes only exact ones). On a complete cylinder or
//! coaxial sleeve the profiles keep between its endcaps and walls; on any other body (a partial
//! wall) they keep inside the picked face, a rectangle in angle and height, and exact booleans
//! check that the raised or sunk material meets nothing else of the body: first an annular
//! sector over the profiles' angles and heights standing on the wall, then, where that meets the
//! body, each profile's own raised or sunk solid (#12029). Touching along the wall is not meeting.
//! A partial outside wall's wrap carries on across either of its lines onto a rectangular plane
//! face tangent to it there, as one developable strip ([`chain`], #5358): the plane's part is
//! laid flat, exactly. A raised wrap carries on onto a second outside round tangent to the wall
//! there too, wrapped about that round's own axis.
mod chain;
mod flat;
mod scan;
#[cfg(test)]
mod scan_tests;
mod strip;
mod wall;

use cad_geom::det::DetMath;
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::Body;
use solidcraft_kernel::api::forms as form;
use solidcraft_kernel::api::record::brep::history::Change;
use solidcraft_kernel::api::record::brep::{Brep, Curve, Curve2, Frame, Surface};
use solidcraft_kernel::api::refusals::NoCroppedSlab;
use solidcraft_kernel::api::topology::TopoLoop;
use solidcraft_kernel::assemble::{AFace, AUse, Assembly, AssemblyError};
use solidcraft_kernel::history::FaceOrigin;
use solidcraft_kernel::offset::Surf;
use solidcraft_kernel::{KernelError, Result, guard};
use solidcraft_math::numbered::{NumberedLoop, NumberedRegion};
use solidcraft_math::prelude::*;

fn fail(s: &str) -> KernelError {
    KernelError::Invalid(format!("cylinder emboss: {s}"))
}
/// Why a profile clear of a partial wall's endcaps is refused: it runs past a side edge of the
/// wall (#34336). `wall` is the width round the wall between its side edges, the planes tangent
/// to it included when `flats`, and the rounds when `rounds`; the profile's width round the wall is its box's
/// ([`cad_geom::profile::Region2Geom::bounds`]), which follows its curves, not their control points.
fn past_side_edge(region: &Region2, wall: f64, flats: bool, rounds: bool, tol: f64) -> KernelError {
    let width = region.bounds().size().x;
    let on = match (flats, rounds) {
        (_, true) => "the wall with the faces tangent to it",
        (true, false) => "the wall with the planes tangent to it",
        (false, false) => "the wall",
    };
    let fix = if width >= wall - 2.0 * tol { "make the profile narrower" } else { "move the profile round onto the wall" };
    fail(&format!("profile runs past a side edge of the cylindrical wall: it is {width:.2} mm wide round the wall, and {on} {wall:.2} mm; {fix}"))
}
/// Why a profile that runs past an end face of the wall is refused. `wall` is the wall's height
/// along its axis; the profile's height is its box's, as in [`past_side_edge`].
fn past_end_face(region: &Region2, wall: f64, tol: f64) -> KernelError {
    let height = region.bounds().size().y;
    let fix = if height > wall + 2.0 * tol { "make the profile shorter" } else { "move the profile along the axis onto the wall" };
    fail(&format!(
        "profile runs past an end face of the cylindrical wall: it is {height:.2} mm tall along the axis, and the wall {wall:.2} mm; {fix}"
    ))
}
/// Why a profile that goes the whole way round a wall is refused where it reaches the wall's end.
const FULL_TURN_AT_END: &str =
    "a profile that wraps a full turn cannot reach an end face of the cylindrical wall yet; end it short of the end face or make it narrower";
/// Why a profile as wide as a complete wall's circumference does not close into a ring
/// ([`full_turn_bands`]), for the refusal that says so and what to change (#30309).
#[derive(Clone, Copy, Debug)]
enum NotBand {
    /// It has a hole.
    Hole,
    /// One of its edges is not a straight line.
    Curved,
    /// It is narrower or wider than the circumference, so it does not wrap a full turn.
    NotFullTurn,
    /// It reaches or passes an end face of the wall.
    AtEnd,
    /// Its edges are straight, but it is not a rectangle of two edges round the wall and two along
    /// the axis (an edge slants, or steps in from the rectangle's sides).
    NotRectangle,
    /// It is a band, and touches or overlaps another band along the axis.
    Touching,
    /// It is a band, embossed with a profile that is not one.
    WithOthers,
    /// It is a band, on a wall stored as several faces.
    SplitWall,
    /// None of the above: no profile, or a loop of no edges.
    Unknown,
}
impl NotBand {
    /// The refusal: what is wrong with the profile, and what to do.
    fn refusal(self) -> KernelError {
        fail(match self {
            NotBand::Hole => {
                "a profile that wraps a full turn cannot have a hole yet; remove the hole or make the profile narrower than the wall's circumference"
            }
            NotBand::Curved => {
                "a profile that wraps a full turn cannot have a curved edge yet; give it straight edges, two round the wall and two along the axis, or make it narrower than the wall's circumference"
            }
            NotBand::AtEnd => FULL_TURN_AT_END,
            NotBand::NotRectangle => {
                "a profile that wraps a full turn cannot be any shape but a rectangle yet; give it four straight edges, two round the wall and two along the axis, or make it narrower than the wall's circumference"
            }
            NotBand::Touching => {
                "two profiles that wrap a full turn cannot touch or overlap along the axis; leave a gap between them or draw them as one profile"
            }
            NotBand::WithOthers => {
                "a profile that wraps a full turn cannot be embossed together with one that does not close into a ring yet; emboss it on its own"
            }
            NotBand::SplitWall => {
                "a profile cannot wrap a full turn round a cylindrical wall that is in several faces yet; make it narrow enough to lie on one of the faces"
            }
            NotBand::NotFullTurn | NotBand::Unknown => {
                "a profile that wraps a full turn does not close into a ring; make it narrower than the wall's circumference"
            }
        })
    }
}
/// Why an emboss onto a picked face is refused when a profile lies off it, and what to do.
const NOT_ON_FACE: &str = "a profile does not lie on the cylindrical face it is tangent to (it is off the face, or in a cut or hole of it)";
/// Why a profile that runs over an edge of a picked face with a cut in it is refused.
const CROSSES_AN_EDGE: &str = "profile crosses an edge of the cylindrical face (a cut's, a seam's or an endcap's)";
/// Why a wall whose boundary has a curve the wrap cannot follow is refused: its outline is read
/// only as boxes round such curves, and a profile reaches one.
const REACHES_CURVED_CUT: &str =
    "a profile reaches a curved cut on the wall that cannot be wrapped yet (only edges along the axis, round it and a plane's cut across it can)";
/// Why profiles of which one ends on an end face of a wall with a cut in it are refused where the
/// cut lies inside any of them: each one's solid is then cut from the body or joined to it whole,
/// and would bridge the cut.
const CUT_INSIDE_AT_END: &str = "a profile has a cut in the wall inside it, and that profile or another reaches an end face of the cylindrical wall; keep the profiles clear of the cut";
/// Why a sunk profile over a cut is refused where the body stands on the wall there.
const UNDER_A_BOSS: &str = "the sunk profile runs under material that stands on the cylindrical wall; keep it clear of that";
/// The most pieces of the profiles [`point_on_wall`] looks at: a side that runs along a cut's edge is
/// halved all over, and the others with it eight times and more.
const MOST_PIECES: usize = 4096;
/// How thick the slabs are that tell what lies over and under the wall's surface at a cut, mm.
const SKIN: f64 = 0.01;
const NOT_FITTING: &str = "the sketch is not fitting the selected target face. Either scale the face up or the sketch down";
/// Why an emboss onto a picked face is refused where its sketch is on the face, but the floor of
/// the cut lies the depth under the face and is too small for the sketch (#21567): under a face
/// that narrows, as a cone's side does, the floor is smaller than the face.
const PAST_FLOOR: &str = "the sketch is on the selected target face, but at this depth the floor of the cut is too small for the sketch. \
     Either make the depth smaller or scale the sketch down";
/// [`PAST_FLOOR`] for a raised emboss, whose top lies the depth over the face: in a bore, say.
const PAST_TOP: &str = "the sketch is on the selected target face, but at this depth the top of the raised shape is too small for the sketch. \
     Either make the depth smaller or scale the sketch down";
/// Why a wrap is refused where the sketch plane is square to the axis and the profiles lie apart
/// in the direction that then moves nothing along the wall (#37064).
const ACROSS_AXIS: &str =
    "this sketch plane is square to the cylinder's axis, so the profiles would all land at one height; draw them on a plane along the axis";
/// Why a wrap onto an outside wall is refused where the sketch plane is tangent to the wall with
/// its normal towards the axis: the sketch is seen from inside the wall. A sketch is turned to
/// face the other way by the Flip choice of Redefine Sketch Plane (`sketch.redefine`'s `flip`).
const FACES_INWARD: &str = "the sketch faces into the cylinder: its plane is tangent to the outside wall and is seen from inside it; flip the sketch so that it faces outwards (Redefine Sketch Plane onto the same plane, with Flip set to Horizontal or Vertical, or to None if the sketch is already flipped)";
/// Why an emboss is refused where the pick is as near two sides of the body under a profile.
const AMBIGUOUS_SIDE: &str = "the picked point is as near two sides of the body under a profile; pick a point nearer the side to raise";
/// Why an emboss is refused where its profiles cover a pole of a freeform face (#21347).
const AT_POLE: &str = "not supported yet: the profiles cover a pole of the selected face, where it cannot be offset; move them off the pole";
/// The start of every refusal of an emboss onto a picked face ([`refuse`]).
const REFUSED: &str = "emboss: ";
/// A refusal of an emboss onto a picked face.
fn refuse(s: &str) -> KernelError {
    KernelError::Invalid(format!("{REFUSED}{s}"))
}
/// The refusal of an emboss whose profiles `missed` (by index in `regions`) lie off the picked
/// face. `place` says where they are, for the message; it may give nothing.
fn not_fitting(missed: &[usize], regions: &[Region2], place: Place) -> KernelError {
    refuse_naming(NOT_FITTING, ["lies off it", "lie off it"], missed, regions, place)
}
/// The refusal of an emboss whose profiles `past` (by index in `regions`) are on the picked face
/// but run past the floor of the cut, or past the top when `raised`, the depth away from the face.
fn past_depth(past: &[usize], regions: &[Region2], raised: bool, place: Place) -> KernelError {
    if raised {
        refuse_naming(PAST_TOP, ["runs past the top", "run past the top"], past, regions, place)
    } else {
        refuse_naming(PAST_FLOOR, ["runs past the floor", "run past the floor"], past, regions, place)
    }
}
/// The refusal `why` of an emboss onto a picked face, naming the profiles `named` (by index in
/// `regions`) it is about: what `one` of them does, or what `several` do. `place` says where they
/// are, for the message; it may give nothing.
fn refuse_naming(why: &str, [one, several]: [&str; 2], named: &[usize], regions: &[Region2], place: Place) -> KernelError {
    let numbers: Vec<String> = named.iter().map(|i| (i + 1).to_string()).collect();
    let which = match numbers.split_last() {
        Some((last, [])) => format!("profile {last} of {} {one}", regions.len()),
        Some((last, rest)) => format!("profiles {} and {last} of {} {several}", rest.join(", "), regions.len()),
        None => return refuse(why),
    };
    let about: Vec<&Region2> = named.iter().filter_map(|i| regions.get(*i)).collect();
    let at = match place(&about) {
        at if at.is_empty() => at,
        at => format!(": {at}"),
    };
    refuse(&format!("{why} ({which}{at})"))
}
/// Says where profiles of an emboss are, in words its user knows: the texts they belong to, or
/// their places in the sketch.
pub type Place<'a> = &'a dyn Fn(&[&Region2]) -> String;
/// Whether `error`, an error's text, is an emboss refused by the face picked for it ([`refuse`]):
/// the sketch is not fitting it, or does not meet it. A cylinder wrap's refusal is not one.
/// A freeform face's pole and two-sides refusals count too.
#[must_use]
pub fn refused_by_picked_face(error: &str) -> bool {
    error.contains(&KernelError::Invalid(REFUSED.to_owned()).to_string())
}
fn angle(p: Vec3, o: Vec3, axis: Vec3, radial: Vec3, tangent: Vec3) -> f64 {
    wall::angle_about(p, o, axis, radial, tangent)
}
fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// For a plane tangent to a cylinder about the axis `a` of radius `r` through `o`: the direction
/// from the axis to the tangent line, and the direction the wrapped profile's x runs in (found by
/// [`wall::wall_frame`]). An exterior wall needs the plane's normal pointing away from the axis.
fn wall_frame(normal: Vec3, w: Vec3, a: Vec3, r: f64, convex: bool, tol: f64) -> Option<(Vec3, Vec3)> {
    let f = wall::wall_frame(normal, w, a, r, convex, tol)?;
    Some((f.radial, f.tangent))
}

/// The angles a wall face spans about the axis, seen from `radial`: from one of its arcs about
/// the axis (a face of one loop of four edge uses: two arcs and two lines, or a whole turn's two
/// circles and its seam used twice).
fn wall_angles(body: &Body, face: usize, o: Vec3, axis: Vec3, radial: Vec3, tangent: Vec3) -> Option<(f64, f64)> {
    let loops = body.topology().face_loops(face)?;
    let [TopoLoop::Edges(edges)] = loops.as_slice() else { return None };
    if edges.len() != 4 {
        return None;
    }
    for (edge, _) in edges {
        let e = body.edge_exact(*edge as usize)?;
        let Curve::Circle { frame, .. } = &e.curve else { continue };
        let z = Vec3::from(frame.x_axis).cross(Vec3::from(frame.y_axis));
        if z.dot(axis).abs() < 1.0 - 1e-9 {
            continue;
        }
        // The wall spans the angles of the arc's ends about the angle of its middle (a whole
        // turn, from the seam, for a wall in one piece). The ends are measured: `interval` is on
        // the circle's NURBS form where it has one, whose parameter is not the angle.
        let point = |t: f64| curve_point(&e.curve, t).ok().flatten();
        let [t0, t1] = solidcraft_kernel::curves::curve_interval(&e.curve, e.form.as_ref(), e.interval)?;
        let (p0, p1) = (point(t0)?, point(t1)?);
        let am = angle(point(0.5 * (t0 + t1))?, o, axis, radial, tangent);
        if p0.dist(p1) <= 1e-9 * (1.0 + p0.len()) {
            return Some((am - std::f64::consts::PI, am + std::f64::consts::PI));
        }
        let from_middle = |p: Vec3| {
            let d = (angle(p, o, axis, radial, tangent) - am).rem_euclid(std::f64::consts::TAU);
            if d > std::f64::consts::PI { d - std::f64::consts::TAU } else { d }
        };
        let (d0, d1) = (from_middle(p0), from_middle(p1));
        return Some((am + d0.min(d1), am + d0.max(d1)));
    }
    None
}

/// The body's record, for the queries below (a mesh body has none).
/// The point of `curve` at the parameter `t`, from the kernel ([`solidcraft_kernel::curves::curve_at`]):
/// `None` where it has none there, refused where the kernel cannot evaluate the curve.
fn curve_point(curve: &Curve, t: f64) -> std::result::Result<Option<Vec3>, solidcraft_kernel::curves::CurveRefused> {
    Ok(solidcraft_kernel::curves::curve_at(curve, t, solidcraft_kernel::curves::CurveOrder::Point)?.map(|a| a.point()))
}

fn record(body: &Body) -> Result<Brep> {
    solidcraft_kernel::brep_record(body)
}

/// How many faces `body` has, read from its kernel rather than its record. A mesh body is
/// refused as reading its record refuses it.
fn brep_face_count(body: &Body) -> Result<usize> {
    if body.is_mesh() {
        return Err(KernelError::Invalid("native B-rep: mesh bodies are source blobs, not B-rep".into()));
    }
    Ok(body.face_count())
}

/// The analytic surface face `face` of `body` lies on, with its outward side, from the body's
/// exact surface and side ([`Body::face_exact`], [`Body::face_sense`]): what [`solidcraft_kernel::offset::surf_of`] reads
/// from the record, without the record.
pub(crate) fn face_surf(body: &Body, face: usize) -> Option<Surf> {
    solidcraft_kernel::api::brep_values::surf_from(&body.face_exact(face)?.surface, body.face_sense(face)?)
}

/// Certify a tessellated pick and project it onto the cylinder used by emboss.
pub fn cylinder_emboss_anchor(body: &Body, face: usize, at: Vec3) -> Result<Vec3> {
    if !at.is_finite() || at.len() > 1e9 {
        return Err(fail("invalid selected face point"));
    }
    guard("cylinder emboss anchor", || {
        if face >= brep_face_count(body)? {
            return Err(fail("selected face"));
        }
        let Some(Surf::Cylinder { o, a, r, .. }) = face_surf(body, face) else {
            return Err(fail("selected face is not a cylindrical wall"));
        };
        let w = at - o;
        let radial = w - a * w.dot(a);
        if (radial.len() - r).abs() > (body.size() * 1e-3).max(1e-3).min(r * 0.05) {
            return Err(fail("selected point is too far from cylinder"));
        }
        Ok(o + a * w.dot(a) + radial.normalized().ok_or_else(|| fail("radial point"))? * r)
    })
}

/// Certify a pick on face `face` and put it on the face's surface: a plane, a cylinder (either
/// side) or a sphere. A pick on another surface is kept as given.
pub fn emboss_anchor(body: &Body, face: usize, at: Vec3) -> Result<Vec3> {
    if !at.is_finite() || at.len() > 1e9 {
        return Err(refuse("invalid selected face point"));
    }
    guard("emboss anchor", || {
        if face >= brep_face_count(body)? {
            return Err(refuse("selected face"));
        }
        let near = (body.size() * 1e-3).max(1e-3);
        let onto = |c: Vec3, r: f64, w: Vec3| -> Result<Vec3> {
            if (w.len() - r).abs() > near.min(r * 0.05) {
                return Err(refuse("selected point is too far from the face"));
            }
            Ok(c + w.normalized().ok_or_else(|| refuse("radial point"))? * r)
        };
        match face_surf(body, face) {
            Some(Surf::Plane { n, d }) => {
                let off = at.dot(n) - d;
                if off.abs() > near {
                    return Err(refuse("selected point is too far from the face"));
                }
                Ok(at - n * off)
            }
            Some(Surf::Cylinder { o, a, r, .. }) => {
                let h = a * (at - o).dot(a);
                onto(o + h, r, at - o - h)
            }
            Some(Surf::Sphere { c, r, .. }) => onto(c, r, at - c),
            _ => Ok(at),
        }
    })
}

/// One solid piece of a projected emboss or deboss ([`emboss_project_pieces`]).
pub struct ProjectedPiece {
    pub body: Body,
    /// Which faces of `body` came from the slab between the face's offsets: the cap or the floor, and
    /// the one a little past the picked face on its other side. `None` where the kernel gives no
    /// history.
    pub from_slab: Option<Vec<bool>>,
}

/// The faces of `body` with an origin that `from` takes; `None` without a history.
fn faces_from(body: &Body, from: impl Fn(&FaceOrigin) -> bool) -> Option<Vec<bool>> {
    Some(body.history()?.faces.iter().map(|face| face.origins.iter().any(&from)).collect())
}

/// Build the solid pieces that [`emboss_project_face`] joins to or cuts from `body`, without
/// applying the final boolean so callers can track each boolean step's kernel lineage. `place`
/// says in a refusal where the profiles it names are: those off the face, or those on the face
/// that run past the floor or the top the depth away from the face (#21567).
pub fn emboss_project_pieces(
    body: &Body,
    face: usize,
    at: Vec3,
    plane: &Plane,
    regions: &[Region2],
    depth: f64,
    place: Place,
) -> Result<Vec<ProjectedPiece>> {
    body.require_brep("emboss")?;
    if !depth.is_finite() || depth.abs() < 1e-6 || depth.abs() > 1e6 || regions.is_empty() || regions.len() > 4096 {
        return Err(refuse("needs finite nonzero depth and 1..4096 profiles"));
    }
    if !at.is_finite() || at.len() > 1e9 || Plane::new(plane.origin, plane.x, plane.y).is_none() || !plane.origin.is_finite() {
        return Err(refuse("invalid sketch frame or selected point"));
    }
    guard("emboss", || {
        let faces = brep_face_count(body)?;
        if face >= faces {
            return Err(refuse("selected face"));
        }
        // Profiles that share an edge are one profile (a cut or a join of touching prisms would
        // meet along coincident faces).
        let tol = (body.size() * 1e-7).max(1e-7);
        let numbered: Vec<NumberedRegion> = solidcraft_math::numbered::number_regions(regions).iter().map(NumberedRegion::oriented).collect();
        let (joined, touched) = join_touching(numbered, tol)?;
        let merged: Vec<Region2>;
        let regions = if touched {
            merged = joined.iter().map(NumberedRegion::region).collect();
            merged.as_slice()
        } else {
            regions
        };
        let d = depth.abs();
        // The slab reaches a little past the face on the side away from the depth, so the pieces
        // overlap the body rather than touch it.
        let overlap = (d * 0.2).clamp(0.1, 2.0);
        let (lo, hi) = if depth > 0.0 { (-overlap, d) } else { (-d, overlap) };
        if let Some(Surf::Cylinder { o, a, r, convex }) = face_surf(body, face) {
            // The prisms below reach at most the radius either side of the wall (further, they
            // would meet the ring's far side), so a deeper slab would be cut short.
            if d + overlap >= r {
                return Err(refuse("the depth must stay below the cylinder's radius"));
            }
            // SMLib does not thicken a whole wall, so the slab is the exact ring between the
            // offsets' radii, as long as the selected face along the axis (the body where the
            // face's edges do not bound it).
            let (r_in, r_out) = if convex { (r + lo, r + hi) } else { (r - hi, r - lo) };
            // The wall is every face of the body on this cylinder: a wall is stored as several
            // faces between its seams.
            let tol = (body.size() * 1e-7).max(1e-7);
            let on_cylinder = |f: usize| {
                matches!(face_surf(body, f), Some(Surf::Cylinder { o: fo, a: fa, r: fr, convex: fc })
                    if fc == convex && (fr - r).abs() <= tol && fa.dot(a).abs() > 1.0 - 1e-8 && (fo - o - a * (fo - o).dot(a)).len() <= tol)
            };
            let wall: Vec<usize> = (0..faces).filter(|f| *f == face || on_cylinder(*f)).collect();
            let heights = wall.iter().map(|f| face_axial_bounds(body, *f, o, a)).collect::<Result<Vec<_>>>()?;
            let (z_lo, z_hi) = match heights.iter().copied().collect::<Option<Vec<_>>>() {
                Some(spans) => spans.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), (a, b)| (l.min(*a), h.max(*b))),
                None => span(body.exact_bounds()?, o, a),
            };
            let base = o + a * z_lo;
            let length = z_hi - z_lo;
            let outer = solidcraft_kernel::cylinder(base, a, r_out, length)?;
            let slab = if r_in > 1e-6 {
                solidcraft_kernel::boolean(&outer, &solidcraft_kernel::cylinder(base, a, r_in, length)?, solidcraft_kernel::BoolOp::Cut)?
                    .ok_or_else(|| refuse("slab"))?
            } else {
                outer
            };
            let w = at - o;
            let radial_at = (w - a * w.dot(a)).normalized().ok_or_else(|| refuse("selected point is on the axis"))?;
            // Text reads round the wall when the sketch's x runs round it, along the axis otherwise.
            let (kx, ky) = (plane.x.dot(a), plane.y.dot(a));
            let along_axis = kx.abs() > ky.abs();
            let reading = if along_axis { plane.y } else { plane.x };
            let v = reading.cross(a).normalized().unwrap_or(radial_at);
            let radial0 = if v.dot(radial_at) >= 0.0 { v } else { -v };
            let t = a.cross(radial0);
            let tangent0 = if t.dot(reading) >= 0.0 { t } else { -t };
            let (u0, z0) = ((plane.origin - o).dot(tangent0), (plane.origin - o).dot(a));
            let angles: Vec<_> = wall
                .iter()
                .map(|f| wall_angles(body, *f, o, a, radial0, tangent0).or_else(|| outline_angles(body, *f, o, a, radial0, tangent0, r, tol)))
                .collect();
            let tau = std::f64::consts::TAU;
            // A sketch point's angle about the axis and height along it, as the wall lays it out.
            let (tx, ty) = (plane.x.dot(tangent0), plane.y.dot(tangent0));
            let laid = |p: Vec2| ((u0 + p.x * tx + p.y * ty) / r, z0 + p.x * kx + p.y * ky);
            let centres: Vec<[f64; 2]> = regions.iter().map(|reg| reg.centroid()).map(|c| [c.x, c.y]).collect();
            if cad_geom::cylinder::stacks_at_one_height([kx, ky], [tx, ty], &centres, tol) {
                return Err(refuse(ACROSS_AXIS));
            }
            let eps = 1e-9 * (1.0 + body.size());
            // On a face of the wall: within its angles, whole turns aside, and heights, where its
            // edges give them.
            let on_wall = |(theta, height): (f64, f64)| {
                angles.iter().zip(&heights).any(|(turn, along)| {
                    turn.is_none_or(|(alo, ahi)| (theta - (alo - eps)).rem_euclid(tau) <= ahi - alo + 2.0 * eps)
                        && along.is_none_or(|(zl, zh)| (zl - eps..=zh + eps).contains(&height))
                })
            };
            let mut prisms = Vec::new();
            let mut missed = Vec::new();
            // On the wall, but past the floor or the top: the ring's inner circle (#21567).
            let mut past = Vec::new();
            for (i, reg) in regions.iter().enumerate() {
                let c = reg.centroid();
                let (theta, height) = laid(c);
                // The whole region must lie on the wall, not just its centre: the corners of its
                // box (the map is linear, so they bound it). shortcut: the outline's polyline
                // within 1e-4, so a curve may bulge past the box by that much.
                let (lo2, hi2) = reg
                    .outer
                    .polyline(1e-4)
                    .iter()
                    .fold((c, c), |(l, h), p| (Vec2::new(l.x.min(p.x), l.y.min(p.y)), Vec2::new(h.x.max(p.x), h.y.max(p.y))));
                let corners = [lo2, Vec2::new(hi2.x, lo2.y), hi2, Vec2::new(lo2.x, hi2.y)];
                // The prism runs square to the wall at the centroid, so a point `s` round it lands
                // at the angle asin(s / r), not s / r. Where the depth goes towards the axis, a
                // point past the ring's inner circle misses the cap or floor.
                let reach = if convex == (depth > 0.0) { 1.0 } else { r_in / r };
                let lands = |reach: f64, (t, h): (f64, f64)| (t - theta).abs() <= reach && on_wall((theta + (t - theta).det_asin(), h));
                if !on_wall((theta, height)) || !corners.into_iter().all(|p| lands(reach, laid(p))) {
                    // Width remains a size problem even for a transverse plane. Only name
                    // orientation when its constant height is known to miss the whole wall.
                    let too_wide = corners.into_iter().any(|p| (laid(p).0 - theta).abs() > reach);
                    let height_off_wall = heights.iter().all(|along| along.is_some_and(|(zl, zh)| !(zl - eps..=zh + eps).contains(&z0)));
                    if !too_wide && height_off_wall && cad_geom::cylinder::plane_is_transverse(plane.normal().into(), a.into()) {
                        return Err(refuse("the sketch plane must face the selected wall: parallel to the axis and outside it"));
                    }
                    // It is on the wall where it lands there by the wall's own reach, the one a
                    // depth away from the axis has: then the inner circle alone is too small for it.
                    if on_wall((theta, height)) && corners.into_iter().all(|p| lands(1.0, laid(p))) {
                        past.push(i);
                    } else {
                        missed.push(i);
                    }
                    continue;
                }
                // Once one is off, the rest are only looked at, to name them all.
                if !missed.is_empty() || !past.is_empty() {
                    continue;
                }
                let radial = radial0 * theta.det_cos() + tangent0 * theta.det_sin();
                let tangent = tangent0 * theta.det_cos() - radial0 * theta.det_sin();
                let at_c = o + a * height + radial * r;
                let (x, y) = if along_axis { (a * kx.signum(), tangent) } else { (tangent, a * ky.signum()) };
                // The region keeps its sketch coordinates: the frame's origin sits so its centroid lands on the wall.
                let Some(local) = Plane::new(at_c - x * c.x - y * c.y, x, y) else { continue };
                // Through the ring under the whole region, where its inside falls `sag` away from the
                // region's tangent plane at its widest, short of the ring's far side.
                let w = cad_geom::cylinder::region_half_width([c.x, c.y], [lo2.x, lo2.y], [hi2.x, hi2.y], along_axis);
                let pad = cad_geom::cylinder::ring_pad(r, r_in, w, d + overlap, overlap);
                prisms.extend(solidcraft_kernel::extrude(&local, std::slice::from_ref(reg), -pad, pad)?);
            }
            if !missed.is_empty() {
                return Err(not_fitting(&missed, regions, place));
            }
            if !past.is_empty() {
                return Err(past_depth(&past, regions, depth > 0.0, place));
            }
            return fitted_pieces(body, face, at, plane, regions, &prisms, None, &slab, None, place);
        }
        // Any other face takes the profiles projected along the sketch normal.
        let projected = |slab: Body, at_face: Option<AtFace<'_>>| {
            let (h0, h1) = span(slab.exact_bounds()?, plane.origin, plane.normal());
            let (start, end) = (h0 - d - 1.0, h1 + d + 1.0);
            let prisms = solidcraft_kernel::extrude(plane, regions, start, end)?;
            fitted_pieces(body, face, at, plane, regions, &prisms, Some((start, end)), &slab, at_face, place)
        };
        // The slab between the whole face's offsets by `from` and by `to`.
        let between = |from: f64, to: f64| {
            let sheet = solidcraft_kernel::surfaces::offset_faces(body, &[face], from, (body.size() * 1e-7).max(1e-7))?;
            solidcraft_kernel::thicken(&sheet, to - from, false)
        };
        let at_face = AtFace { slab: &|| if depth > 0.0 { between(lo, 0.0) } else { between(0.0, hi) }, raised: depth > 0.0 };
        let whole = || projected(between(lo, hi)?, Some(at_face));
        // A lemon (a turned barrel's side, #34092) had no analytic surface before it was read as a
        // torus, so it takes the cropped slab below, as it did then.
        if solidcraft_kernel::face_surface(body, face).is_some_and(|s| !s.is_lemon()) {
            return whole();
        }
        // A freeform face's offset is certified patch by patch and never at a pole, so only the
        // part under the profiles is offset (#21347). Where that does not give every profile its
        // piece, the whole face is offset, so whatever that way builds is still built.
        let cropped = guard("emboss", || match solidcraft_kernel::surfaces::emboss_slab_under(body, face, at, plane, regions, lo, hi)? {
            Ok(slab) => projected(slab, None).map(Ok),
            Err(why) => Ok(Err(why)),
        });
        // Told by the stop's own state, not by the error's words.
        let two_sides = match cropped {
            Ok(Ok(pieces)) => return Ok(pieces),
            // The whole face has that pole too, so it cannot be offset either.
            Ok(Err(NoCroppedSlab::Pole)) => return Err(refuse(AT_POLE)),
            Ok(Err(NoCroppedSlab::TwoSides)) => true,
            Ok(Err(NoCroppedSlab::NoPiece)) => false,
            Err(e) if stopped() => return Err(e),
            Err(_) => false,
        };
        whole().map_err(|e| if two_sides && !stopped() { refuse(AMBIGUOUS_SIDE) } else { e })
    })
}

/// How [`fitted_pieces`] tells a profile that is on the face, but past the floor or the top the
/// depth away from the face, from one that is off the face (#21567).
#[derive(Clone, Copy)]
struct AtFace<'a> {
    /// Builds the part of the slab that ends at the face itself, on the side away from the depth.
    slab: &'a dyn Fn() -> Result<Body>,
    /// Whether the emboss is raised: such a profile runs past its top, else past the floor.
    raised: bool,
}

/// The part of each of `prisms`, one for each of `regions`, that `slab`, between offsets of face
/// `face`, keeps: every profile must reach the face. `prism_heights` are the ends along the sketch normal of prisms projected
/// onto the face; `None` for prisms laid on a cylinder. With `at_face`, a profile that `slab` does
/// not keep but the slab's part at the face does is on the face, and is refused as past the floor
/// or the top instead (#21567); with `None`, every profile `slab` does not keep is off the face.
#[allow(clippy::too_many_arguments)]
fn fitted_pieces(
    body: &Body,
    face: usize,
    at: Vec3,
    plane: &Plane,
    regions: &[Region2],
    prisms: &[Body],
    prism_heights: Option<(f64, f64)>,
    slab: &Body,
    at_face: Option<AtFace<'_>>,
    place: Place,
) -> Result<Vec<ProjectedPiece>> {
    // Every region must reach the face: one that misses it would leave its letter out. Each is
    // worked out alone, so they are made beside each other; a text or a pattern has hundreds.
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let numbered: Vec<(usize, &Body)> = prisms.iter().enumerate().collect();
    let made = solidcraft_kernel::map_on_threads(&numbered, threads, |(i, prism)| {
        let region = regions.get(*i).filter(|_| regions.len() == prisms.len());
        fitted_piece(body, face, at, plane, region, prism, prism_heights, slab, prisms.len() == 1)
    });
    let mut pieces = Vec::new();
    let mut missed = Vec::new();
    for (i, piece) in made.into_iter().enumerate() {
        match piece.unwrap_or_else(|| Err(KernelError::Internal("emboss: a profile's piece was not made".into())))? {
            Some(piece) => pieces.push(piece),
            None => missed.push(i),
        }
    }
    if !missed.is_empty() {
        let Some(AtFace { slab: build, raised }) = at_face else { return Err(not_fitting(&missed, regions, place)) };
        // Asked only once the emboss is refused. Where the part at the face cannot be built or
        // asked, the profile counts as off the face, as it did before; a stop is passed on.
        let near = match build() {
            Ok(near) => Some(near),
            Err(e) if stopped() => return Err(e),
            Err(_) => None,
        };
        let mut off = Vec::new();
        for i in &missed {
            let on_face = match (&near, prisms.get(*i)) {
                (Some(near), Some(prism)) => {
                    match fitted_pieces(body, face, at, plane, regions, std::slice::from_ref(prism), prism_heights, near, None, place) {
                        Ok(_) => true,
                        Err(e) if stopped() => return Err(e),
                        Err(_) => false,
                    }
                }
                _ => false,
            };
            if !on_face {
                off.push(*i);
            }
        }
        return Err(if off.is_empty() { past_depth(&missed, regions, raised, place) } else { not_fitting(&off, regions, place) });
    }
    if pieces.is_empty() {
        return Err(refuse("the profile does not meet the selected face"));
    }
    Ok(pieces)
}

/// The part of one prism of [`fitted_pieces`] that `slab` keeps; `None` where its profile misses
/// the face. `region`: the profile the prism was made of, where that is known. `alone`: there is
/// no other prism.
#[allow(clippy::too_many_arguments)]
fn fitted_piece(
    body: &Body,
    face: usize,
    at: Vec3,
    plane: &Plane,
    region: Option<&Region2>,
    prism: &Body,
    prism_heights: Option<(f64, f64)>,
    slab: &Body,
    alone: bool,
) -> Result<Option<ProjectedPiece>> {
    use solidcraft_kernel::BoolOp::{Cut, Intersect};
    // What is left of the prism is nearly always asked for too, and takes as long. A lone prism,
    // a web round hundreds of holes, has it made beside the piece.
    let ops: &[solidcraft_kernel::BoolOp] = if alone && prism_heights.is_some() { &[Intersect, Cut] } else { &[Intersect] };
    let mut made = solidcraft_kernel::map_on_threads(ops, ops.len(), |op| solidcraft_kernel::boolean(prism, slab, *op)).into_iter();
    let lost = || Err(KernelError::Internal("emboss: a profile's piece was not made".into()));
    let Some(piece) = made.next().flatten().unwrap_or_else(lost)? else { return Ok(None) };
    let from_slab = faces_from(&piece, |o| matches!(o, FaceOrigin::Face { operand: 1, .. }));
    let Some((start, end)) = prism_heights else { return Ok(Some(ProjectedPiece { body: piece, from_slab })) };
    // A face can cross the prism more than once: both sides of a tube or of a closed body. Where
    // the crossing nearest the pick alone separates the prism's ends, it is the one raised; the
    // others are the far side, which the profile only reaches through the body (#34357). `None`
    // for an intersection in one patch.
    if let Some((patch, others)) = nearest_projected_patch(body, face, at, piece.lumps()?)?
        && patch_separates_ends(prism, region, &patch, &others, slab, plane, start, end)?
    {
        // The history of a patch is over the whole intersection, not over prism and slab (#42753).
        let from_slab =
            from_slab.and_then(|whole| faces_from(&patch, |o| matches!(o, FaceOrigin::Face { operand: 0, face } if whole.get(*face) == Some(&true))));
        return Ok(Some(ProjectedPiece { body: patch, from_slab }));
    }
    // Otherwise keep the whole intersection where cutting the whole slab leaves exactly two parts,
    // including when it has several patches.
    let rest = match made.next() {
        Some(rest) => rest.unwrap_or_else(lost)?,
        None => solidcraft_kernel::boolean(prism, slab, Cut)?,
    };
    let whole_slab_fits = rest.is_some_and(|rest| rest.lumps().is_ok_and(|parts| parts.len() == 2));
    Ok(whole_slab_fits.then_some(ProjectedPiece { body: piece, from_slab }))
}

/// Emboss (`depth > 0`) or deboss (`depth < 0`) `regions` onto face `face` of `body`, `at` a
/// point on it. Each region is cut out of a slab between offsets of the face, so the raised or
/// sunk cap follows the face at `depth`, then joined to or cut from the body. On a cylinder
/// (either side) each region is laid on the wall at its centroid's arc length from the sketch;
/// on any other face it is projected along the sketch normal.
pub fn emboss_project_face(body: &Body, face: usize, at: Vec3, plane: &Plane, regions: &[Region2], depth: f64) -> Result<Body> {
    let pieces = emboss_project_pieces(body, face, at, plane, regions, depth, &|_| String::new())?.into_iter().map(|p| p.body).collect();
    guard("emboss", || apply_pieces(body, pieces, depth))
}

/// Resolve separate crossings by distance to the exact picked face point: the nearest, and the
/// others.
fn nearest_projected_patch(body: &Body, face: usize, at: Vec3, patches: Vec<Body>) -> Result<Option<(Body, Vec<Body>)>> {
    if patches.len() < 2 {
        return Ok(None);
    }
    let Some(pick) = solidcraft_kernel::point_closest(at, body, solidcraft_kernel::Members::Faces(&[face]))? else { return Ok(None) };
    let mut ranked = Vec::with_capacity(patches.len());
    for patch in patches {
        let faces: Vec<_> = (0..patch.face_count()).collect();
        let Some(hit) = solidcraft_kernel::point_closest(pick.to, &patch, solidcraft_kernel::Members::Faces(&faces))? else { return Ok(None) };
        ranked.push((hit.distance, patch));
    }
    ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
    let [(first, patch), (second, next_patch), ..] = ranked.as_slice() else { return Ok(None) };
    let tol = body.tolerance().max(patch.tolerance()).max(next_patch.tolerance());
    Ok((second - first > tol).then(|| (patch.clone(), ranked.iter().skip(1).map(|(_, other)| other.clone()).collect())))
}

/// Does cutting the prism with just this patch leave one part against each original cap?
///
/// Where the `others` the slab makes lie clear above or below the patch, a prism of the same
/// profile that ends between them is cut with the slab instead, which is the same question: the
/// ends left off are whole prisms on its caps. The patch's own walls lie on the prism's, all of
/// them, and a web round hundreds of holes takes many minutes to cut with those. Where that way
/// fails, the patch is cut from the whole prism after all.
#[allow(clippy::too_many_arguments)]
fn patch_separates_ends(
    prism: &Body,
    region: Option<&Region2>,
    patch: &Body,
    others: &[Body],
    slab: &Body,
    plane: &Plane,
    start: f64,
    end: f64,
) -> Result<bool> {
    use solidcraft_kernel::BoolOp::Cut;
    let one_on_each_cap = |rest: Option<Body>, start: f64, end: f64| -> Result<bool> {
        let Some(rest) = rest else { return Ok(false) };
        let parts = rest.lumps()?;
        let has_cap = |part, h| solidcraft_kernel::splitface::has_cap_at(part, plane, h, end - start);
        Ok(matches!(parts.as_slice(), [a, b] if (has_cap(a, start) && has_cap(b, end)) || (has_cap(b, start) && has_cap(a, end))))
    };
    let short = || -> Result<Option<bool>> {
        let Some(region) = region else { return Ok(None) };
        let Some((from, to)) = room_beside(patch, others, plane, start, end)? else { return Ok(None) };
        let made = solidcraft_kernel::extrude(plane, std::slice::from_ref(region), from, to)?;
        let Ok([short]) = <[Body; 1]>::try_from(made) else { return Ok(None) };
        one_on_each_cap(solidcraft_kernel::boolean(&short, slab, Cut)?, from, to).map(Some)
    };
    answer_or(short(), || one_on_each_cap(solidcraft_kernel::boolean(prism, patch, Cut)?, start, end))
}

/// The answer a quicker way gave, or `other`'s where it gave none or failed. Stopped work is no
/// failure of that way: it is passed on.
fn answer_or<T>(quick: Result<Option<T>>, other: impl FnOnce() -> Result<T>) -> Result<T> {
    match quick {
        Ok(Some(answer)) => Ok(answer),
        Err(e @ KernelError::Stopped(_)) => Err(e),
        Ok(None) | Err(_) => other(),
    }
}

/// The heights over `plane`, within `start..end`, that hold `patch` and none of the `others`, each
/// halfway to the next of those; `None` where one of them is not clear above or below the patch.
fn room_beside(patch: &Body, others: &[Body], plane: &Plane, start: f64, end: f64) -> Result<Option<(f64, f64)>> {
    let heights = |b: &Body| Ok::<_, KernelError>(span(b.exact_bounds()?, plane.origin, plane.normal()));
    let (low, high) = heights(patch)?;
    let clear = 1e-3 * (end - start);
    let (mut from, mut to) = (start, end);
    for other in others {
        let (l, h) = heights(other)?;
        if h + clear < low {
            from = from.max(f64::midpoint(h, low));
        } else if high + clear < l {
            to = to.min(f64::midpoint(high, l));
        } else {
            return Ok(None);
        }
    }
    Ok(Some((from, to)))
}

/// The heights of a box's corners above `o` along `dir`: lowest and highest.
fn span(b: solidcraft_geom::Aabb3, o: Vec3, dir: Vec3) -> (f64, f64) {
    let corners =
        [b.min.x, b.max.x].into_iter().flat_map(|x| [b.min.y, b.max.y].into_iter().flat_map(move |y| [b.min.z, b.max.z].map(|z| Vec3::new(x, y, z))));
    corners.map(|p| (p - o).dot(dir)).fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| (l.min(x), h.max(x)))
}

/// Join (`depth > 0`) or cut the emboss pieces: all at once where they make one tool, else one by
/// one. Every piece must apply: one that cannot refuses the whole emboss, so no letter goes missing.
fn apply_pieces(body: &Body, pieces: Vec<Body>, depth: f64) -> Result<Body> {
    if pieces.is_empty() {
        return Err(refuse("the profile does not meet the selected face"));
    }
    let op = if depth > 0.0 { solidcraft_kernel::BoolOp::Union } else { solidcraft_kernel::BoolOp::Cut };
    if let Ok(Some(tool)) = solidcraft_kernel::ops::join_pieces(pieces.clone())
        && let Ok(Some(result)) = solidcraft_kernel::boolean(body, &tool, op)
    {
        return Ok(result);
    }
    let mut current = body.clone();
    for piece in &pieces {
        current = solidcraft_kernel::boolean(&current, piece, op)
            .map_err(|e| KernelError::Failed(format!("emboss: a profile could not be applied to the face: {e}")))?
            .ok_or_else(|| refuse("a profile would leave nothing of the body"))?;
    }
    Ok(current)
}

/// [`apply_pieces`], with the body it makes checked.
fn applied(body: &Body, pieces: Vec<Body>, depth: f64) -> Result<Body> {
    let result = apply_pieces(body, pieces, depth)?;
    if !result.validity().is_empty() {
        return Err(fail("the embossed body is not a closed manifold"));
    }
    Ok(result)
}

/// Wrap sketch arc length around a cylindrical wall (outside, or a bore), retaining exact radial depth.
/// Profiles of any segments must lie inside one uninterrupted wall face, up to its ends; on a
/// complete cylinder or sleeve, across its seam as well (the body is turned about its axis to
/// clear it).
pub fn emboss_cylinder(body: &Body, plane: &Plane, regions: &[Region2], depth: f64) -> Result<Body> {
    emboss_impl(body, None, plane, regions, depth, false)?.body(body, depth)
}

/// As [`emboss_cylinder`], requiring the saved selected point to identify that wall.
pub fn emboss_cylinder_at(body: &Body, at: Vec3, plane: &Plane, regions: &[Region2], depth: f64) -> Result<Body> {
    if !at.is_finite() || at.len() > 1e9 {
        return Err(fail("invalid selected face point"));
    }
    emboss_impl(body, Some(at), plane, regions, depth, false)?.body(body, depth)
}

/// What an emboss on a cylindrical wall makes: the body, or for a sunk profile on a wall with a cut in
/// it the cavities to cut from the body, so that whoever cuts them keeps the names of its faces.
#[allow(clippy::large_enum_variant)] // Body holds a whole body; an emboss returns one once per build
pub enum CylinderEmboss {
    Body(Body),
    Cavities(Vec<Body>),
}

/// As [`emboss_cylinder_at`], with the cavities a sunk profile takes from a wall with a cut in it
/// left to the caller to cut.
pub fn emboss_cylinder_parts_at(body: &Body, at: Vec3, plane: &Plane, regions: &[Region2], depth: f64) -> Result<CylinderEmboss> {
    if !at.is_finite() || at.len() > 1e9 {
        return Err(fail("invalid selected face point"));
    }
    match emboss_impl(body, Some(at), plane, regions, depth, false)? {
        EmbossOutcome::Cavities(cavities) => Ok(CylinderEmboss::Cavities(cavities)),
        made => made.body(body, depth).map(CylinderEmboss::Body),
    }
}

#[allow(clippy::large_enum_variant)] // as `CylinderEmboss`
enum EmbossOutcome {
    Body(Body),
    Cavities(Vec<Body>),
    Anchor(usize, Vec3),
    NoMatch,
}
impl EmbossOutcome {
    /// The body made of `from` by an emboss of `depth`.
    fn body(self, from: &Body, depth: f64) -> Result<Body> {
        match self {
            Self::Body(body) => Ok(body),
            Self::Cavities(cavities) => applied(from, cavities, depth),
            Self::Anchor(..) | Self::NoMatch => Err(fail("unexpected qualification result")),
        }
    }
}

/// Qualify a tangent cylindrical target without changing it. A tangent exterior
/// cylinder with an unsupported profile or depth returns an explicit error;
/// a body without such a tangent wall returns `None` for planar compatibility.
/// The anchor lies on a validated profile boundary, clear of endcaps, and of seams unless the
/// profiles cross the seam of a complete cylinder or sleeve (its whole wall is then the target).
pub fn infer_cylinder_emboss(body: &Body, plane: &Plane, regions: &[Region2], depth: f64) -> Result<Option<(usize, Vec3)>> {
    if body.is_mesh() {
        return Ok(None);
    }
    guard("cylinder emboss inference", || {
        let faces = brep_face_count(body)?;
        let tol = (body.size() * 1e-8).max(1e-8);
        let mut tangent = false;
        let mut surfaces: Option<Vec<Option<Surf>>> = None;
        for face in 0..faces {
            if face >= 50_000 {
                return Err(fail("target search exceeds face work limit"));
            }
            if let Some(Surf::Cylinder { o, a, r, convex }) = face_surf(body, face) {
                // The sketch plane touches this wall from either side: take the wall's frame
                // as seen from the plane's side (the bore's form), then turn the tangent for
                // an exterior wall so the wrap runs the same way round as the face.
                if let Some((radial, bore_x)) = wall_frame(plane.normal(), plane.origin - o, a, r, false, tol) {
                    let wrap_x = if convex { -bore_x } else { bore_x };
                    let inward = radial.dot(plane.normal()) < 0.0;
                    // Every supported uninterrupted wall uses one angle interval
                    // around this tangent normal, contained in (-pi,pi). A remote
                    // footprint entirely outside even that global interval cannot
                    // select this body, regardless of other unsupported faces.
                    if !profile_interval_overlaps(plane, regions, o, wrap_x, -std::f64::consts::PI * r, std::f64::consts::PI * r)? {
                        continue;
                    }
                    if let Some((lo, hi)) = wall_angles(body, face, o, a, radial, wrap_x) {
                        if lo >= -tol / r || hi <= tol / r {
                            // The plane touches the wall on its edge, or not at all.
                            let axes = flat::Axes { o, axis: a, radial, tangent: wrap_x, r };
                            if depth < 0.0 || !convex || inward {
                                continue;
                            }
                            let surfaces = surfaces.get_or_insert_with(|| (0..faces).map(|f| face_surf(body, f)).collect());
                            if !runs_on_from_flat(body, surfaces, face, &axes, (lo, hi), plane, regions, tol)? {
                                continue;
                            }
                        }
                        if !profile_interval_overlaps(plane, regions, o, wrap_x, lo * r, hi * r)? {
                            continue;
                        }
                    }
                    let relevant = match face_axial_bounds(body, face, o, a)? {
                        Some((lo, hi)) => profile_interval_overlaps(plane, regions, o, a, lo, hi)?,
                        None => true,
                    };
                    if relevant && convex && inward {
                        return Err(fail(FACES_INWARD));
                    }
                    tangent |= relevant;
                }
            }
        }
        if !tangent {
            return Ok(None);
        }
        match emboss_impl(body, None, plane, regions, depth, true)? {
            EmbossOutcome::Anchor(index, at) => Ok(Some((index, at))),
            EmbossOutcome::NoMatch => Ok(None),
            EmbossOutcome::Body(_) | EmbossOutcome::Cavities(_) => Err(fail("unexpected construction result")),
        }
    })
}

/// As [`infer_cylinder_emboss`], for an emboss with no face picked. Where every wall the sketch
/// touches is an outside round it touches along the round's edge, the profiles lie on the flat face
/// beside it, and a raised one that no single round can take is `None`: it is raised flat from that
/// face, as without the round, and [`stands_off_round`] tells. The wrap is built here to know. With
/// the wall's face and point comes whether the sketch touches its walls on their edges only.
pub fn infer_unpicked_cylinder_emboss(body: &Body, plane: &Plane, regions: &[Region2], depth: f64) -> Result<Option<(usize, Vec3, bool)>> {
    let found = infer_cylinder_emboss(body, plane, regions, depth);
    if matches!(found, Ok(None))
        || !(depth > 0.0)
        || body.is_mesh()
        || !guard("cylinder emboss inference", || touches_edges_only(body, plane, regions))?
    {
        return Ok(found?.map(|(face, at)| (face, at, false)));
    }
    let built = found.and_then(|found| match found {
        Some((face, at)) => emboss_cylinder_at(body, at, plane, regions, depth).map(|_| Some((face, at, true))),
        None => Ok(None),
    });
    match built {
        Err(e) if stopped() => Err(e),
        Err(_) => Ok(None),
        built => built,
    }
}

/// Whether the kernel's work on this thread was cancelled: a refusal is then not an answer.
fn stopped() -> bool {
    solidcraft_kernel::stop_token().is_some_and(|t| t.is_cancelled()) || solidcraft_kernel::watch::cancelled()
}

/// Whether every wall the sketch's plane touches where the profiles lie is an outside round that
/// it touches along the round's edge. A wall whose angles cannot be read counts as touched inside.
fn touches_edges_only(body: &Body, plane: &Plane, regions: &[Region2]) -> Result<bool> {
    let tol = (body.size() * 1e-8).max(1e-8);
    for face in 0..brep_face_count(body)? {
        let Some(Surf::Cylinder { o, a, r, convex }) = face_surf(body, face) else { continue };
        let Some((radial, tangent)) = wall_frame(plane.normal(), plane.origin - o, a, r, false, tol) else { continue };
        let plain = wall_angles(body, face, o, a, radial, tangent);
        let Some((lo, hi)) = plain.or_else(|| outline_angles(body, face, o, a, radial, tangent, r, tol)) else { return Ok(false) };
        let inside = lo < -tol / r && hi > tol / r;
        // A bore's edge, or a round's seen from within: passed over already where it reads plainly.
        let seen_from_outside = convex && wall_frame(plane.normal(), plane.origin - o, a, r, true, tol).is_some();
        let other = plain.is_none() && !seen_from_outside;
        if !(inside || other) || !profile_interval_overlaps(plane, regions, o, tangent, lo * r, hi * r)? {
            continue;
        }
        if match face_axial_bounds(body, face, o, a)? {
            Some((lo, hi)) => profile_interval_overlaps(plane, regions, o, a, lo, hi)?,
            None => true,
        } {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether profiles raised straight from the sketch's plane stand off `body` over a round: the plane
/// touches an outside round along its edge, as the flat face beside it does, and a profile covers
/// part of the round, which falls away under it.
pub fn stands_off_round(body: &Body, plane: &Plane, regions: &[Region2]) -> Result<bool> {
    if body.is_mesh() {
        return Ok(false);
    }
    guard("emboss over a round", || {
        let tol = (body.size() * 1e-8).max(1e-8);
        for face in 0..brep_face_count(body)? {
            let Some(Surf::Cylinder { o, a, r, convex: true }) = face_surf(body, face) else { continue };
            let Some((radial, tangent)) = wall_frame(plane.normal(), plane.origin - o, a, r, true, tol) else { continue };
            let angles = wall_angles(body, face, o, a, radial, tangent).or_else(|| outline_angles(body, face, o, a, radial, tangent, r, tol));
            let (Some((lo, hi)), Some((bottom, top))) = (angles, face_axial_bounds(body, face, o, a)?) else { continue };
            // What the round covers of the plane, seen square to it, from the edge they share.
            let across = |angle: f64| r * angle.min(std::f64::consts::FRAC_PI_2).det_sin();
            let (left, right) = if lo.abs() * r <= tol * 10.0 {
                (0.0, across(hi))
            } else if hi.abs() * r <= tol * 10.0 {
                (-across(-lo), 0.0)
            } else {
                continue;
            };
            let margin = tol * 100.0;
            let (low, high) = (Vec2::new(left + margin, bottom + margin), Vec2::new(right - margin, top - margin));
            if low.x >= high.x || low.y >= high.y {
                continue;
            }
            let along = |direction: Vec3| cad_geom::vector::distance_along(arr(plane.origin), arr(o), arr(direction));
            let (s0, z0) = (along(tangent), along(a));
            for region in regions {
                let mut loops = Vec::new();
                for lp in region.loops() {
                    let alone = Region2 { outer: lp.clone(), holes: Vec::new() };
                    let Some(segs) = wall_segments(plane, std::slice::from_ref(&alone), s0, z0, tangent, a) else { return Ok(false) };
                    if segs.iter().any(|s| reaches_box(*s, low, high, tol, &mut 256)) {
                        return Ok(true);
                    }
                    loops.push(Loop2 { segs });
                }
                // No outline comes over the round: the profile covers all of it, or none, so any
                // point of it tells.
                let mut loops = loops.into_iter();
                if let Some(outer) = loops.next()
                    && scan::region_contains(&Region2 { outer, holes: loops.collect() }, low)
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    })
}

/// Whether the profiles run on round the outside wall face `face` from the flat face beside it,
/// when the sketch's plane is that flat face's own (#21420). The plane then touches the wall along
/// the wall's edge: an end of its angles `span` is at angle 0. The flat face must be one the wrap
/// carries on onto ([`flat::tangent_flats`]), or a second round tangent there, and the profiles must lie on both sides of the edge:
/// profiles on one of the two faces alone are not wrapped from here. Only raised profiles ask:
/// sunk ones are cut straight in from the flat face, which leaves nothing hanging past the round.
#[allow(clippy::too_many_arguments)]
fn runs_on_from_flat(
    body: &Body,
    surfaces: &[Option<Surf>],
    face: usize,
    wall: &flat::Axes,
    span: (f64, f64),
    plane: &Plane,
    regions: &[Region2],
    tol: f64,
) -> Result<bool> {
    if span.0.abs().min(span.1.abs()) * wall.r > tol * 10.0 {
        return Ok(false);
    }
    let along = |direction: Vec3| cad_geom::vector::distance_along(arr(plane.origin), arr(wall.o), arr(direction));
    let Some(segs) = wall_segments(plane, regions, along(wall.tangent), along(wall.axis), wall.tangent, wall.axis) else {
        return Ok(false);
    };
    // Between two crossings of the edge a segment stays on one side of it, so its ends and one
    // point of each stretch say which sides it is on.
    let (mut below, mut above) = (false, false);
    for s in &segs {
        let mut cuts = crossings(s, 0.0);
        cuts.extend([0.0, 1.0]);
        cuts.sort_by(f64::total_cmp);
        let middles = cuts.windows(2).filter_map(|w| Some(0.5 * (w.first()? + w.get(1)?)));
        for x in middles.map(|t| s.point_at(t).x).chain([s.start().x, s.end().x]) {
            below |= x < -tol * 100.0;
            above |= x > tol * 100.0;
        }
    }
    if !(below && above) {
        return Ok(false);
    }
    let Some(heights) = face_axial_bounds(body, face, wall.o, wall.axis)? else { return Ok(false) };
    Ok(flat::tangent_flats(body, surfaces, face, wall, span, heights, true, tol).iter().any(|f| f.x.abs() <= tol * 10.0))
}

/// How far a wrap reaches round a wall, its own part `wall` and the faces it carries on onto.
fn strip_round(flats: &[flat::Flat], wall: (f64, f64)) -> (f64, f64) {
    let lo = flats.iter().filter(|f| f.side < 0.0).map(|f| f.x - f.width).fold(wall.0, f64::min);
    let hi = flats.iter().filter(|f| f.side > 0.0).map(|f| f.x + f.width).fold(wall.1, f64::max);
    (lo, hi)
}

/// Whether raised profiles lie, round the wall face `face`, within what a wrap on it reaches.
#[allow(clippy::too_many_arguments)]
fn wrap_holds(
    body: &Body,
    surfaces: &[Option<Surf>],
    face: usize,
    wall: &flat::Axes,
    span: (f64, f64),
    plane: &Plane,
    regions: &[Region2],
    tol: f64,
) -> Result<bool> {
    let Some(heights) = face_axial_bounds(body, face, wall.o, wall.axis)? else { return Ok(false) };
    let along = |direction: Vec3| cad_geom::vector::distance_along(arr(plane.origin), arr(wall.o), arr(direction));
    let Some(segs) = wall_segments(plane, regions, along(wall.tangent), along(wall.axis), wall.tangent, wall.axis) else {
        return Ok(false);
    };
    let flats = flat::tangent_flats(body, surfaces, face, wall, span, heights, true, tol);
    let (lo, hi) = strip_round(&flats, (span.0 * wall.r, span.1 * wall.r));
    let (lo, hi) = (Vec2::new(lo + tol, f64::NEG_INFINITY), Vec2::new(hi - tol, f64::INFINITY));
    Ok(segs.iter().all(|s| clear_within(*s, lo, hi, tol, &mut 256)))
}

/// Whether faces `a` and `b` of `body` share a straight edge.
fn meet_along_a_line(body: &Body, a: usize, b: usize) -> bool {
    let edges = |f: usize| -> Vec<u32> { body.topology().face_edge_loops(f).unwrap_or_default().into_iter().flatten().map(|(e, _)| e).collect() };
    let other = edges(b);
    edges(a).iter().any(|e| other.contains(e) && body.edge_exact(*e as usize).is_some_and(|e| matches!(e.curve, Curve::Line { .. })))
}

/// Whether a body contains an analytic cylindrical wall, outside or a bore. This bounded
/// preflight avoids resolving cylinder placement context for ordinary planar targets.
pub fn has_cylinder_emboss_wall(body: &Body) -> Result<bool> {
    if body.is_mesh() {
        return Ok(false);
    }
    guard("cylinder emboss target", || {
        let faces = brep_face_count(body)?;
        if faces > 50_000 {
            return Err(fail("target search exceeds face work limit"));
        }
        Ok((0..faces).any(|face| matches!(face_surf(body, face), Some(Surf::Cylinder { .. }))))
    })
}

fn emboss_impl(body: &Body, anchor: Option<Vec3>, plane: &Plane, regions: &[Region2], depth: f64, qualify: bool) -> Result<EmbossOutcome> {
    body.require_brep("cylinder emboss")?;
    if !depth.is_finite() || depth.abs() < 1e-6 || depth.abs() > 1e6 || regions.is_empty() || regions.len() > 4096 {
        return Err(fail("needs finite nonzero depth and 1..4096 profiles"));
    }
    if !plane.origin.is_finite()
        || !plane.x.is_finite()
        || !plane.y.is_finite()
        || (plane.x.len() - 1.0).abs() > 1e-8
        || (plane.y.len() - 1.0).abs() > 1e-8
        || plane.x.dot(plane.y).abs() > 1e-8
    {
        return Err(fail("invalid sketch frame"));
    }
    guard("cylinder emboss", || {
        let faces = brep_face_count(body)?;
        if faces > 50_000 || body.edge_count() > MAX_TARGET_EDGES {
            return Err(fail("target exceeds face work limit"));
        }
        let tol = (body.size() * 1e-8).max(1e-8);
        let surfaces: Vec<Option<Surf>> = (0..faces).map(|f| face_surf(body, f)).collect();
        let mut candidates = Vec::new();
        // The candidates the sketch's plane touches along their edge ([`runs_on_from_flat`]).
        let mut from_flat = Vec::new();
        let mut outlines: std::collections::HashMap<usize, Vec<WallLoop>> = std::collections::HashMap::new();
        // Why a wall's boundary could not be read, kept for the refusal that follows from it.
        let mut unread: std::collections::HashMap<usize, String> = std::collections::HashMap::new();
        for (fi, s) in surfaces.iter().enumerate() {
            let Some(Surf::Cylinder { o, a, r, convex }) = *s else { continue };
            let Some((radial, tangent)) = wall_frame(plane.normal(), plane.origin - o, a, r, convex, tol) else {
                continue;
            };
            let rectangle = wall_angles(body, fi, o, a, radial, tangent).filter(|_| rectangular_wall(body, fi, a));
            let (alo, ahi) = match rectangle {
                Some(angles) => angles,
                None => {
                    // A face of any other shape (a slot or a notch cut across it): its boundary
                    // is read exactly, and the profiles' own points say which turn of the wall
                    // they lie on.
                    let on_wall_of = |p: Vec2| {
                        let w = plane.dir_to_world(p) + (plane.origin - o);
                        Vec2::new(w.dot(tangent), w.dot(a))
                    };
                    let probes: Vec<Vec2> = regions
                        .first()
                        .map(|reg| std::iter::once(reg.interior_point()).chain(reg.outer.segs.iter().map(Seg2::start)).collect())
                        .unwrap_or_default();
                    let read = wall_outline(body, fi, o, a, radial, tangent, r, tol);
                    if let Err(why) = &read {
                        unread.insert(fi, why.clone());
                    }
                    if let Ok(loops) = read {
                        // A sunk profile may run over a cut, so a probe in the box round a cut's
                        // curve places it: what it takes of the body is checked once it is built.
                        let turn = probes.iter().find_map(|p| holds(&loops, on_wall_of(*p), r, tol));
                        let over = || probes.iter().find_map(|p| undecided(&loops, on_wall_of(*p), r, tol));
                        // All of them can lie in a cut while a side between them runs over the wall.
                        let side = || {
                            let ends = loops.iter().flat_map(|l| &l.edges).map(WallEdge::bounds);
                            let ends = ends.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), (bl, bh)| (l.min(bl.y), h.max(bh.y)));
                            let first = regions.get(..1)?;
                            let at = on_wall_of(Vec2::ZERO);
                            let segs = wall_segments(plane, first, at.x, at.y, tangent, a)?;
                            TURNS.into_iter().find(|turn| point_on_wall(&on_turn(&loops, *turn, r), segs.iter().copied(), ends, tol).is_some())
                        };
                        if let Some(turn) = turn.or_else(|| (depth < 0.0).then(|| over().or_else(side)).flatten()) {
                            let outline = on_turn(&loops, turn, r);
                            let xs = outline.iter().flat_map(|l| l.edges.iter().map(WallEdge::bounds));
                            let (xlo, xhi) = xs.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), (bl, bh)| (l.min(bl.x), h.max(bh.x)));
                            outlines.insert(fi, outline);
                            candidates.push((fi, o, a, r, convex, radial, tangent, xlo / r, xhi / r));
                            continue;
                        }
                        // A probe in the box round a curve the wrap cannot follow cannot be placed.
                        if probes.iter().any(|p| undecided(&loops, on_wall_of(*p), r, tol).is_some()) {
                            unread.insert(fi, REACHES_CURVED_CUT.to_string());
                        }
                    }
                    match wall_angles(body, fi, o, a, radial, tangent) {
                        Some(angles) => angles,
                        None => continue,
                    }
                }
            };
            if !outlines.contains_key(&fi) && (alo >= -tol / r || ahi <= tol / r) {
                let axes = flat::Axes { o, axis: a, radial, tangent, r };
                if depth < 0.0 || !convex || !runs_on_from_flat(body, &surfaces, fi, &axes, (alo, ahi), plane, regions, tol)? {
                    continue;
                }
                from_flat.push(fi);
            }
            candidates.push((fi, o, a, r, convex, radial, tangent, alo, ahi));
        }
        // Several walls of one radius can touch the sketch's plane (a revolved part's walls at
        // different heights, either side of a groove). Those whose angles and heights the
        // profiles cannot reach (conservative bounds) are not candidates; of the rest, the saved
        // pick names the one between its own ends.
        if candidates.len() > 1 {
            let mut reached = Vec::new();
            for c in candidates {
                let (fi, o, a, r, tangent, alo, ahi) = (c.0, c.1, c.2, c.3, c.6, c.7, c.8);
                let along = profile_interval_overlaps(plane, regions, o, tangent, alo * r, ahi * r)?;
                let up = match face_axial_bounds(body, fi, o, a)? {
                    Some((lo, hi)) => profile_interval_overlaps(plane, regions, o, a, lo, hi)?,
                    None => true,
                };
                if along && up {
                    reached.push(c);
                }
            }
            candidates = reached;
        }
        // A wall the plane touches between its edges goes before one it touches on its edge.
        if candidates.iter().any(|c| !from_flat.contains(&c.0)) {
            candidates.retain(|c| !from_flat.contains(&c.0));
        }
        // Two rounds that meet along the line the sketch touches.
        let meeting = match candidates.as_slice() {
            [first, second] if from_flat.contains(&first.0) && meet_along_a_line(body, first.0, second.0) => Some([*first, *second]),
            _ => None,
        };
        let mut anchor = anchor;
        if candidates.len() > 1
            && let Some(at) = anchor
        {
            let mut picked = Vec::new();
            for c in candidates {
                let (fi, o, a, r) = (c.0, c.1, c.2, c.3);
                let h = (at - o).dot(a);
                let on = ((at - o - a * h).len() - r).abs() <= tol * 10.0;
                if on && face_axial_bounds(body, fi, o, a)?.is_some_and(|(lo, hi)| h > lo + tol && h < hi - tol) {
                    picked.push(c);
                }
            }
            candidates = picked;
        }
        // The wrap from either of the two follows both, but each carries on past its own far edge
        // only, onto a face tangent there. The round picked (or the first) stands unless the
        // profiles need the other one's.
        if let Some([first, second]) = meeting
            && let Some(kept) = candidates.first().copied()
        {
            let other = if kept.0 == first.0 { second } else { first };
            let holds = |c: &(usize, Vec3, Vec3, f64, bool, Vec3, Vec3, f64, f64)| {
                let axes = flat::Axes { o: c.1, axis: c.2, radial: c.5, tangent: c.6, r: c.3 };
                wrap_holds(body, &surfaces, c.0, &axes, (c.7, c.8), plane, regions, tol)
            };
            candidates = if !holds(&kept)? && holds(&other)? {
                anchor = None;
                vec![other]
            } else {
                vec![kept]
            };
        }
        let chosen = match candidates.as_slice() {
            [] => {
                // A wall whose boundary could not be read says why, not only that it was passed over.
                let why = unread.values().min().map_or(String::new(), |w| format!(" ({w})"));
                return Err(fail(&format!("sketch must be tangent to one cylindrical wall, outside or inside, clear of its seam{why}")));
            }
            [one] => *one,
            [first, ..] if from_flat.contains(&first.0) => {
                return Err(fail(
                    "the profiles run off the flat face onto a round on each side of it, which is not supported yet; emboss each side on its own",
                ));
            }
            _ => return Err(fail("ambiguous cylindrical face")),
        };
        let (fi, o, axis, r, outside, radial, tangent, alo, ahi) = chosen;
        let outline = outlines.remove(&fi);
        if qualify && !profile_interval_overlaps(plane, regions, o, tangent, alo * r, ahi * r)? {
            return Ok(EmbossOutcome::NoMatch);
        }
        // A complete cylinder or coaxial sleeve is checked against its own walls; any other body
        // is bounded by the picked face, and the raised or sunk material is checked against the
        // whole body after the profiles are mapped.
        let whole = if outline.is_some() { None } else { complete_wall(body, &surfaces, o, axis, r, outside, tol) };
        let (lo, hi) = match whole {
            Some(w) => (w.lo, w.hi),
            None => {
                if outline.is_none() && !rectangular_wall(body, fi, axis) {
                    let why = unread.get(&fi).map_or(String::new(), |w| format!(": {w}"));
                    return Err(fail(&format!("the cylindrical face must be bounded by two arcs round its axis and two lines along it{why}")));
                }
                face_axial_bounds(body, fi, o, axis)?.ok_or_else(|| fail("cylindrical face bounds"))?
            }
        };
        // A body whose every face is the same at any turn about the axis (a complete cylinder or
        // sleeve, a cup) is the same solid turned, so where its wall face has its seam is a detail
        // of how it was built: profiles that would cross the seam are wrapped onto the body turned
        // so the face's angles centre on theirs (tangency-labs/solidcore#3409, #32002). Profiles
        // already clear of it are wrapped as they were. A wall face of a whole turn is tried too;
        // the turn itself refuses a body that is not the same turned.
        let s0 = (plane.origin - o).dot(tangent);
        let z0 = (plane.origin - o).dot(axis);
        let full_turn = outline.is_none() && ahi - alo >= std::f64::consts::TAU * (1.0 - 1e-9);
        let turned = match (whole.is_some() || full_turn).then(|| wall_segments(plane, regions, s0, z0, tangent, axis)).flatten() {
            Some(segs) => turned_clear(body, &surfaces, fi, &flat::Axes { o, axis, radial, tangent, r }, (alo, ahi), &segs, tol)?,
            None => None,
        };
        // A cut in the wall rules that out, and a cut can even move the seam to its own edge. A sunk
        // profile there is cut from the body, so only the wall's form is turned for it.
        let reseamed = if depth < 0.0 && outline.is_some() && ahi - alo >= std::f64::consts::TAU * (1.0 - 1e-6) {
            let axes = flat::Axes { o, axis, radial, tangent, r };
            match wall_segments(plane, regions, s0, z0, tangent, axis) {
                Some(segs) => turned_form(body, fi, &axes, (alo, ahi), (lo, hi), &segs, tol)?,
                None => None,
            }
        } else {
            None
        };
        // The record the result is assembled from: the turned body's, or the body's own.
        let (rec, alo, ahi) = match turned {
            Some(t) => t,
            None => (record(body)?, alo, ahi),
        };
        let (reseamed, alo, ahi) = match reseamed {
            Some((form, lo, hi)) => (Some(form), lo, hi),
            None => (None, alo, ahi),
        };
        // A partial outside wall carries the wrap on onto the planes tangent to it (#5358). Raised
        // profiles that lie on the wall alone take nothing from those planes, so they may end on
        // its end faces as on any other wall (#36613).
        let on_wall_alone = depth > 0.0
            && wall_segments(plane, regions, s0, z0, tangent, axis).is_some_and(|segs| {
                let (xlo, xhi) = (alo * r + tol * 100.0, ahi * r - tol * 100.0);
                segs.iter().all(|s| clear_within(*s, Vec2::new(xlo, f64::NEG_INFINITY), Vec2::new(xhi, f64::INFINITY), tol, &mut 256))
            });
        let flats = if whole.is_none() && outside && outline.is_none() && !on_wall_alone {
            flat::tangent_flats(body, &surfaces, fi, &flat::Axes { o, axis, radial, tangent, r }, (alo, ahi), (lo, hi), depth > 0.0, tol)
        } else {
            Vec::new()
        };
        let (strip_lo, strip_hi) = strip_round(&flats, (alo * r, ahi * r));
        // An infinite cylinder can be tangent while its finite wall is far from
        // the selected footprint. Conservative analytic/control-polygon bounds
        // exclude that body before unsupported-profile or depth diagnostics.
        if qualify && !profile_interval_overlaps(plane, regions, o, axis, lo, hi)? {
            return Ok(EmbossOutcome::NoMatch);
        }
        // Positive depth is out of the material: away from the axis on the outside, towards it in
        // a bore.
        let rr = if outside { r + depth } else { r - depth };
        match whole {
            Some(w) if outside && rr <= w.inner + tol * 10.0 => return Err(fail("depth reaches the axis or inner wall")),
            _ if rr <= tol * 10.0 => return Err(fail("depth reaches the axis")),
            Some(w) if !outside && (!w.outer.is_finite() || rr >= w.outer - tol * 10.0) => {
                return Err(fail("depth breaks through the outer wall"));
            }
            _ => {}
        }
        if let Some(at) = anchor {
            // The saved pick identifies the wall, not the face the sketch is tangent to: every
            // exterior cylindrical face of the body is that wall (a stepped or interrupted
            // cylinder was refused above), stored as several faces between its seams. So the
            // pick lies on it wherever it is on the cylinder between the endcaps (#3782). On a
            // partial wall, on the picked face itself: between its ends and within its angles,
            // so a pick on a neighbouring face of the same cylinder names that face, not this one.
            // A face of a whole turn has no such neighbour, so any angle, its seam's too, is on it.
            let h = (at - o).dot(axis);
            let v = at - o - axis * h;
            let off_face = whole.is_none() && outline.is_none() && !full_turn && {
                // Onto the turn the face's angles start (a whole-turn face's run past ±π).
                let angle = alo + (v.dot(tangent).det_atan2(v.dot(radial)) - alo).rem_euclid(std::f64::consts::TAU);
                angle <= alo + tol / r || angle >= ahi - tol / r
            };
            if (v.len() - r).abs() > tol * 10.0 || h <= lo + tol || h >= hi - tol || off_face {
                return Err(fail("saved selection no longer identifies the sketch's cylindrical face"));
            }
        }
        let mut count = 0usize;
        // The regions mapped onto the wall as given (their loops' turning may differ from the
        // sketch's): profile numbering follows them.
        let mut unoriented = Vec::new();
        for reg in regions {
            let mut loops = Vec::new();
            for lp in std::iter::once(&reg.outer).chain(&reg.holes) {
                count = count.saturating_add(lp.segs.len());
                if count > 4096 {
                    return Err(fail("profile geometry budget"));
                }
                if lp.segs.is_empty() || !lp.is_closed(tol) {
                    return Err(fail("profile geometry budget or open loop"));
                }
                let mut segs = Vec::new();
                for s in &lp.segs {
                    s.check(1e7).map_err(|e| fail(&format!("profile geometry: {e}")))?;
                    let s = on_wall(s, plane, s0, z0, tangent, axis).ok_or_else(|| fail("sketch must lie flat on the cylindrical wall"))?;
                    if s.start().dist(s.end()) < tol && s.length() < tol {
                        return Err(fail("a profile edge of no length"));
                    }
                    segs.push(s);
                }
                loops.push(Loop2 { segs });
            }
            let mut given = loops.into_iter();
            let region = Region2 { outer: given.next().ok_or_else(|| fail("profile"))?, holes: given.collect() };
            unoriented.push(region);
        }
        // On a complete cylinder or coaxial sleeve, rectangular bands whose width matches the
        // full circumference (within tolerance) close into annular ribs or grooves around the
        // axis rather than meeting at a seam.
        let close_tol = (2.0 * tol).max(2.0 * rec.tolerance);
        // Whether the wall is one face of a whole turn, which the bands are built on.
        let one_face = ahi - alo >= std::f64::consts::TAU * (1.0 - 1e-6);
        if whole.is_some()
            && outline.is_none()
            && flats.is_empty()
            && one_face
            && let Ok(bands) = full_turn_bands(&unoriented, r, lo, hi, tol, close_tol)
        {
            if qualify {
                let first = bands.first().ok_or_else(|| fail("empty profile"))?;
                let y_mid = 0.5 * (first.y_lo + first.y_hi);
                let at = o + axis * y_mid + radial * r;
                return Ok(EmbossOutcome::Anchor(fi, at));
            }
            return emboss_full_bands(&rec, body, fi, o, axis, radial, tangent, r, rr, outside, depth > 0.0, &bands, tol);
        }
        // A sunk profile that runs onto or past the face's ends, or a partial wall's sides, is cut
        // from the body as its wrapped cavity (#32011), as a deboss on a planar face is: what it
        // sinks past the face is outside the body, so it cuts nothing there. A raised profile that
        // ends exactly on the face's ends is joined to the body the same way, as its wrapped solid
        // (#36613); one that runs past them would hang over the end, and is refused.
        let mut opens = false;
        for region in &unoriented {
            let mut region_opens = false;
            for lp in region.loops() {
                for s in &lp.segs {
                    // The whole curve, not only its ends, stays clear of the seam and endcaps.
                    let (xlo, xhi) = (strip_lo + tol, strip_hi - tol);
                    // Whether the edge met is a curve the wrap cannot follow, known only by its box.
                    let mut curved = false;
                    // On a face with a cut in it: whether the only edges met are the wall's ends.
                    let mut at_end = false;
                    let clear = match &outline {
                        // On the turned form the cut's edges are not looked for: what the profile takes
                        // is checked once it is built.
                        Some(_) if reseamed.is_some() => false,
                        // Clear of every edge of the face, a cut's as well as a seam's or an endcap's.
                        Some(edges) => {
                            let mut met = edges.iter().flat_map(|l| &l.edges).filter(|edge| edge.meets(*s, tol, &mut 256)).peekable();
                            match met.peek() {
                                Some(edge) => {
                                    curved = matches!(edge, WallEdge::Hull { .. });
                                    at_end = !curved && met.all(|edge| edge.is_end(lo, hi, tol));
                                    false
                                }
                                None => true,
                            }
                        }
                        None => clear_within(*s, Vec2::new(xlo, lo + tol), Vec2::new(xhi, hi - tol), tol, &mut 256),
                    };
                    if curved && depth > 0.0 {
                        return Err(fail(REACHES_CURVED_CUT));
                    }
                    // On a face with a cut in it, a raised profile opens only where it ends on an end
                    // face of the wall: the cut is still an edge it may not meet. A sunk one may run
                    // over the cut too, where there is nothing to take (#15516). Neither runs past
                    // the end.
                    let within_ends = || clear_within(*s, Vec2::new(xlo, lo - tol), Vec2::new(xhi, hi + tol), tol, &mut 256);
                    // A complete wall's seam is still crossed only by turning the body (above).
                    if !clear
                        && depth < 0.0
                        && (outline.is_none() || within_ends())
                        && flats.is_empty()
                        && (whole.is_none() || clear_within(*s, Vec2::new(xlo, f64::NEG_INFINITY), Vec2::new(xhi, f64::INFINITY), tol, &mut 256))
                    {
                        region_opens = true;
                        continue;
                    }
                    if !clear && depth > 0.0 && (outline.is_none() || at_end) && flats.is_empty() && within_ends() {
                        region_opens = true;
                        continue;
                    }
                    if !clear {
                        if whole.is_some()
                            && outline.is_none()
                            && flats.is_empty()
                            && clear_within(*s, Vec2::new(f64::NEG_INFINITY, lo + tol), Vec2::new(f64::INFINITY, hi - tol), tol, &mut 256)
                        {
                            let (bx0, bx1) = region
                                .loops()
                                .flat_map(|l| &l.segs)
                                .map(seg_box)
                                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), (l, h)| (a.min(l.x), b.max(h.x)));
                            if bx1 - bx0 > std::f64::consts::TAU * r + close_tol {
                                return Err(fail("profile wraps past a full turn across the cylinder seam"));
                            }
                            // As wide as the circumference, and not built above as a band that
                            // closes into a ring: say what about it is in the way (#30309).
                            if bx1 - bx0 >= std::f64::consts::TAU * r - close_tol {
                                let why = match full_turn_bands(std::slice::from_ref(region), r, lo, hi, tol, close_tol) {
                                    // No profile of any shape closes on a wall in several faces.
                                    _ if !one_face => NotBand::SplitWall,
                                    Err(own) => own,
                                    // A band on its own: the other profiles keep it from closing.
                                    Ok(_) => match full_turn_bands(&unoriented, r, lo, hi, tol, close_tol) {
                                        Err(NotBand::Touching) => NotBand::Touching,
                                        Err(_) => NotBand::WithOthers,
                                        Ok(_) => NotBand::Unknown,
                                    },
                                };
                                return Err(why.refusal());
                            }
                        }
                        // On a partial wall, profiles clear of both endcaps can only have run
                        // past a side edge of the wall (or of the planes tangent to it): say so,
                        // with the two widths, so the profile can be made narrower or moved (#34336).
                        if whole.is_none() && outline.is_none() && !full_turn {
                            let (ylo, yhi) = (Vec2::new(f64::NEG_INFINITY, lo + tol), Vec2::new(f64::INFINITY, hi - tol));
                            let clear_of_endcaps =
                                unoriented.iter().flat_map(|g| g.loops()).flat_map(|l| &l.segs).all(|t| clear_within(*t, ylo, yhi, tol, &mut 256));
                            if clear_of_endcaps {
                                return Err(past_side_edge(
                                    region,
                                    strip_hi - strip_lo,
                                    !flats.is_empty(),
                                    flats.iter().any(|f| f.round.is_some()),
                                    tol,
                                ));
                            }
                        }
                        if outline.is_some() {
                            return Err(fail(CROSSES_AN_EDGE));
                        }
                        // Which boundary it is: an end face the profile runs past, else a side.
                        let within = |a: Vec2, b: Vec2| region.loops().flat_map(|l| &l.segs).all(|t| clear_within(*t, a, b, tol, &mut 256));
                        // A sunk one may run past the ends (above), so there it is the side.
                        let ends_matter = depth > 0.0 || !flats.is_empty();
                        if ends_matter && !within(Vec2::new(f64::NEG_INFINITY, lo - tol), Vec2::new(f64::INFINITY, hi + tol)) {
                            return Err(past_end_face(region, hi - lo, tol));
                        }
                        if within(Vec2::new(xlo, f64::NEG_INFINITY), Vec2::new(xhi, f64::INFINITY)) {
                            return Err(fail(
                                "profile reaches an end face of a cylindrical wall that planes tangent to it carry on, which is not supported yet; end it short of the end face",
                            ));
                        }
                        if whole.is_none() && !full_turn {
                            return Err(past_side_edge(region, strip_hi - strip_lo, !flats.is_empty(), flats.iter().any(|f| f.round.is_some()), tol));
                        }
                        return Err(fail(if region.bounds().size().x >= std::f64::consts::TAU * r - close_tol {
                            FULL_TURN_AT_END
                        } else {
                            "profile crosses the seam of the cylindrical wall"
                        }));
                    }
                    // Past a seam, on the plane's own outline: a cut may have notched it.
                    if flats.iter().any(|f| !f.holds(*s, tol, &mut 256)) {
                        return Err(fail("profile crosses an edge of a plane tangent to the cylindrical face"));
                    }
                }
            }
            // An opening profile still lies partly on the face: one wholly past it would cut
            // nothing, and the emboss would go without it.
            if region_opens {
                let (bl, bh) = region
                    .loops()
                    .flat_map(|l| &l.segs)
                    .map(seg_box)
                    .fold((Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY)), |(l, h), (sl, sh)| {
                        (Vec2::new(l.x.min(sl.x), l.y.min(sl.y)), Vec2::new(h.x.max(sh.x), h.y.max(sh.y)))
                    });
                if !(bl.x < strip_hi - tol && bh.x > strip_lo + tol && bl.y < hi - tol && bh.y > lo + tol) {
                    return Err(fail("a sunk profile lies off the cylindrical face"));
                }
                opens = true;
            }
            // Every profile, not only the first, lies on this face.
            if let Some(edges) = &outline {
                // A sunk one over a cut is cut from the body; whether it takes anything of it is
                // checked there.
                if depth < 0.0 && (reseamed.is_some() || over_cut(edges, region, (lo, hi), tol)) {
                    // Above a cut that opens an end, a side of the profile can run past that end and
                    // meet no edge: asked of every side, not only of those that met one.
                    let (from, to) = (Vec2::new(f64::NEG_INFINITY, lo - tol), Vec2::new(f64::INFINITY, hi + tol));
                    if !region.loops().flat_map(|l| &l.segs).all(|s| clear_within(*s, from, to, tol, &mut 256)) {
                        return Err(fail(CROSSES_AN_EDGE));
                    }
                    opens = true;
                    continue;
                }
                let found: Vec<Option<bool>> = std::iter::once(region.interior_point())
                    .chain(region.outer.segs.iter().map(Seg2::start))
                    .map(|p| on_face(edges, p, tol))
                    .collect();
                if !found.contains(&Some(true)) {
                    return Err(fail(if found.contains(&None) { REACHES_CURVED_CUT } else { NOT_ON_FACE }));
                }
                // A curve the wrap cannot follow inside the profile: no segment meets its box (so
                // the whole box is on one side of every loop), and one point of it says which.
                let inside = edges.iter().flat_map(|l| &l.edges).any(|e| match e {
                    WallEdge::Hull { a, .. } => scan::region_contains(region, *a),
                    _ => false,
                });
                if inside {
                    return Err(fail(REACHES_CURVED_CUT));
                }
            }
        }
        // With one raised profile open to an end face every one is swept whole. None meets an edge
        // of a cut, so each such edge is inside a profile whole or outside it whole.
        if opens
            && depth > 0.0
            && let Some(edges) = &outline
            && unoriented.iter().any(|region| over_cut(edges, region, (lo, hi), tol))
        {
            return Err(fail(CUT_INSIDE_AT_END));
        }
        // A loop of one closed curve (a circle) is split in two, so each wall has two corners.
        let oriented: Vec<NumberedRegion> = solidcraft_math::numbered::number_regions(&unoriented).iter().map(NumberedRegion::oriented).collect();
        // Profiles that share an edge are one profile.
        let numbered: Vec<NumberedRegion> = join_touching(oriented, tol)?.0.iter().map(|r| r.map_loops(split_single)).collect();
        let mapped: Vec<Region2> = numbered.iter().map(NumberedRegion::region).collect();
        validate_profiles(&mapped, tol)?;
        if qualify {
            let segments = mapped.first().map(|region| &region.outer.segs).ok_or_else(|| fail("empty profile"))?;
            // On a face with a cut in it, a point of the profile between the wall's ends: one moved
            // in from an end (below) could land in the cut.
            let between = |s: &&Seg2| {
                let y = s.point_at(0.5).y;
                outline.is_none() || (y > lo && y < hi)
            };
            let segment = segments.iter().find(between).or(segments.first()).ok_or_else(|| fail("empty profile"))?;
            // A sunk profile over a cut can have that point in the cut, so there it is a point of
            // the profiles on the wall.
            let on_wall = |edges: &Vec<WallLoop>| {
                let segs = mapped.iter().flat_map(Region2::loops).flat_map(|l| &l.segs).copied();
                let inner: Vec<Vec2> = mapped.iter().map(Region2::interior_point).collect();
                TURNS.into_iter().take(if reseamed.is_some() { TURNS.len() } else { 1 }).find_map(|turn| {
                    let edges = on_turn(edges, turn, r);
                    point_on_wall(&edges, segs.clone(), (lo, hi), tol)
                        .or_else(|| inner.iter().copied().find(|p| p.y > lo + tol && p.y < hi - tol && on_face(&edges, *p, tol) == Some(true)))
                })
            };
            let middle = segment.point_at(0.5);
            let in_cut =
                |edges: &&Vec<WallLoop>| depth < 0.0 && !(on_face(edges, middle, tol) == Some(true) && clear_of_cuts(edges, middle, (lo, hi), tol));
            let p = outline.as_ref().filter(in_cut).and_then(on_wall).unwrap_or(middle);
            // On the wall face itself, between its angles and heights: a profile reaching a
            // tangent plane can have this point past the seam, where a replay would not find the
            // wall (#5358). A point inside is kept.
            let inside = |v: f64, a: f64, b: f64| if v > a && v < b { v } else { v.clamp(a + 0.25 * (b - a), b - 0.25 * (b - a)) };
            let p = Vec2::new(inside(p.x, alo * r, ahi * r), inside(p.y, lo, hi));
            let at = o + axis * p.y + (radial * (p.x / r).det_cos() + tangent * (p.x / r).det_sin()) * r;
            return Ok(EmbossOutcome::Anchor(fi, at));
        }
        // On a partial wall: whether the sector over every profile meets the rest of the body (a
        // first check, after which each profile's own solid is checked once it is built).
        let raised = depth > 0.0;
        // The planes the profiles reach past the wall's seams: a segment crossing the seam line,
        // or with an end on it or past it (one in contact is then refused as touching the seam).
        let touch = tol * 100.0;
        let reached: Vec<flat::Flat> = flats
            .into_iter()
            .filter(|f| {
                let past = |x: f64| (x - f.x) * f.side > -touch;
                mapped
                    .iter()
                    .flat_map(|m| m.loops())
                    .flat_map(|l| &l.segs)
                    .any(|s| past(s.start().x) || past(s.end().x) || !crossings(s, f.x).is_empty())
            })
            .collect();
        let mut broad = false;
        if whole.is_none() && reached.is_empty() && !opens {
            broad = meets(body, &wall_sector(o, axis, radial, tangent, r, rr, &mapped)?, raised)?;
        }
        let mut asm = Assembly::from_record(&rec)?;
        let selected = asm.faces.get_mut(fi).and_then(Option::take).ok_or_else(|| fail("face"))?;
        let turned_wall = reseamed.is_some();
        let selected = reseamed.unwrap_or(selected);
        // A form on the face's own arcs takes the footprint's angles about its middle.
        let (x_lo, x_hi) = mapped
            .iter()
            .flat_map(|m| m.loops())
            .flat_map(|l| &l.segs)
            .map(seg_box)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), (l, h)| (a.min(l.x), b.max(h.x)));
        let past = (x_lo, x_hi);
        // Past the seams the footprint lies on the faces beside it: the wall's own part is centred.
        let (x_lo, x_hi) = if reached.is_empty() { (x_lo, x_hi) } else { (x_lo.max(alo * r), x_hi.min(ahi * r)) };
        // A sunk profile running past the face's box (#32011) is cut against the wall's bare
        // cylinder: the face's own form covers only that box, so its footprint takes only lines
        // along the axis or round the wall, exact on the cylinder whatever that form's arcs.
        let past_face = opens && selected.nurbs.is_some() && {
            let (bl, bh) = (Vec2::new(strip_lo - tol, lo - tol), Vec2::new(strip_hi + tol, hi + tol));
            mapped.iter().flat_map(|m| m.loops()).flat_map(|l| &l.segs).any(|s| !clear_within(*s, bl, bh, tol, &mut 256))
        };
        if past_face
            && !mapped.iter().flat_map(|m| m.loops()).flat_map(|l| &l.segs).all(|s| {
                let d = s.end() - s.start();
                matches!(s, Seg2::Line { .. }) && (d.x.abs() <= tol || d.y.abs() <= tol)
            })
        {
            return Err(fail("a sunk profile running past the cylindrical face's edge takes only lines along the axis or round the wall"));
        }
        let axes = flat::Axes { o, axis, radial, tangent, r };
        let wall = Wrap::on(&selected, &axes, (!past_face).then_some(0.5 * (x_lo + x_hi)), tol, asm.tolerance * 0.25);
        if !reached.is_empty() {
            let faces = reached
                .into_iter()
                .map(|f| {
                    let wrap = match (&f.round, asm.faces.get(f.face).and_then(Option::as_ref)) {
                        (Some(axes), Some(face)) => {
                            // The middle of the footprint's part on that round, from the seam.
                            let far = f.x + f.side * f.width;
                            let (lo, hi) = (past.0.max(f.x.min(far)), past.1.min(f.x.max(far)));
                            let middle = 0.5 * (lo + hi) - f.x;
                            Some(Wrap::on(face, axes, Some(middle), tol, asm.tolerance * 0.25))
                        }
                        (Some(_), None) => return Err(fail("tangent round face")),
                        (None, _) => None,
                    };
                    Ok((f, wrap))
                })
                .collect::<Result<Vec<_>>>()?;
            let rebuilt = chain::Chain::new(&wall, faces, rr, depth).build(&mut asm, &selected, fi, &numbered, body, touch)?;
            let mut history: Vec<_> = (0..rec.faces.len())
                .filter(|i| !rebuilt.removed.contains(i))
                .map(|i| solidcraft_kernel::api::history::from_face(0, i, Change::Kept))
                .collect();
            for (f, h) in rebuilt.faces {
                asm.face(f);
                history.push(h);
            }
            let result = solidcraft_kernel::assemble::body_with_history(&asm, body, history)?;
            if !result.validity().is_empty() {
                return Err(fail("rebuilt cylinder is not a closed manifold"));
            }
            return Ok(EmbossOutcome::Body(result));
        }
        if mapped.iter().flat_map(|m| m.loops()).flat_map(|l| &l.segs).any(|seg| !wall.exact(seg)) {
            wall.check_wall_form(&selected, mapped.iter().flat_map(|m| m.loops()).flat_map(|l| &l.segs).find(|seg| !wall.exact(seg)))?;
        }
        // The cap's normal, out of the material, is away from the axis outside and towards it in a
        // bore, raised or sunk.
        let cap_out = outside;
        // The wall's pieces left around the footprints: the face itself, then one per profile
        // hole (the original radius inside it).
        let mut base_patches: Vec<Vec<Vec<AUse>>> = vec![selected.loops.clone()];
        let mut hole_patches = Vec::new();
        let mut footprints = Vec::new();
        let mut added: Vec<AFace> = Vec::new();
        // History of the faces added (walls from their profile segments, the raised or sunk
        // region the profile's end cap), in the order added.
        let mut added_history = Vec::new();
        // Each profile's footprint (its loops as the wall's pieces take them) and its faces in
        // `added`: the solid it raises or sinks, for the clearance check.
        let mut swept_pieces: Vec<(Vec<Vec<AUse>>, std::ops::Range<usize>)> = Vec::new();
        for reg in &numbered {
            let start = added.len();
            let mut footprint = Vec::new();
            let mut cap = Vec::new();
            let region = reg.region();
            let cap_turn = wall.cap_turn(&region, rr);
            for (li, numbered_loop) in reg.loops().enumerate() {
                let lp = &numbered_loop.lp;
                let (base, top, walls) = wall.wrapped_loop(&mut asm, lp, rr, selected.shell, cap_turn)?;
                // One wall per segment, in order.
                added_history.extend((0..walls.len()).map(|j| solidcraft_kernel::api::history::profile(numbered_loop.numbers(j))));
                let hole = reversed(&base);
                footprint.push(hole.clone());
                if li == 0 {
                    footprints.push((lp, hole));
                } else {
                    let index = base_patches.len();
                    base_patches.push(vec![hole]);
                    hole_patches.push((lp, index));
                }
                cap.push(top);
                added.extend(walls);
            }
            added.push(wall.cap(reg, rr, cap_turn, cap, cap_out, selected.shell)?);
            added_history.push(solidcraft_kernel::api::history::cap(true));
            swept_pieces.push((footprint, start..added.len()));
        }
        // Each profile's cavity, from its footprint on the wall's surface down to the floor, cut
        // from the body; or its raised solid, up to its top, joined to it.
        if opens {
            // The cavity's lid is on the wall face's own form where every profile keeps within the
            // face's box (reaching its edges); past it, on the wall's cylinder itself (above).
            let bare = AFace { nurbs: None, domain: None, ..selected.clone() };
            let lid = if past_face { &bare } else { &selected };
            let mut cavities = Vec::with_capacity(swept_pieces.len());
            for (reg, (footprint, range)) in numbered.iter().zip(swept_pieces) {
                let faces = added.get(range).ok_or_else(|| fail("profile faces"))?;
                let segs: Vec<Seg2> = reg.loops().flat_map(|l| l.lp.segs.iter().copied()).collect();
                let cavity = swept(&asm, lid, footprint, faces, raised)?;
                if !raised
                    && let Some(edges) = &outline
                    && (turned_wall || over_cut(edges, &reg.region(), (lo, hi), tol))
                {
                    // The profile as a thin slab on the wall, outside it or inside.
                    let skin = (0.5 * depth.abs()).min(SKIN);
                    let mut slab = |rr: f64, raised: bool| {
                        let (mut footprint, mut faces, region) = (Vec::new(), Vec::new(), reg.region());
                        let turn = wall.cap_turn(&region, rr);
                        let mut cap = Vec::new();
                        for l in reg.loops() {
                            let (base, top, walls) = wall.wrapped_loop(&mut asm, &l.lp, rr, selected.shell, turn)?;
                            footprint.push(reversed(&base));
                            cap.push(top);
                            faces.extend(walls);
                        }
                        faces.push(wall.cap(reg, rr, turn, cap, outside, selected.shell)?);
                        swept(&asm, lid, footprint, &faces, raised)
                    };
                    let (out, into) = if outside { (r + skin, r - skin) } else { (r - skin, r + skin) };
                    // Where the wall is cut away the body can also stand higher than the wall (a
                    // boss): a profile sunk there would hollow it out from below.
                    if meets(body, &slab(out, true)?, true)? {
                        return Err(fail(UNDER_A_BOSS));
                    }
                    // On the wall's own surface, not only under it: a profile wholly in a pocket can still
                    // reach the pocket's floor, which may lie a hair under the wall.
                    let under = slab(into, false)?;
                    let kept = solidcraft_kernel::boolean(&under, body, solidcraft_kernel::BoolOp::Intersect)?;
                    let on_wall = |part: &Body| {
                        (0..part.face_count()).any(|f| matches!(face_surf(part, f), Some(Surf::Cylinder { r: on, .. }) if (on - r).abs() <= tol))
                    };
                    if !kept.as_ref().is_some_and(on_wall) {
                        return Err(fail(NOT_ON_FACE));
                    }
                    // Like one that runs past the face's ends, a profile open to the cut may go
                    // through the wall. One that only comes near the cut may not.
                    if meets(body, &under, false)? {
                        cavities.push(cavity);
                        continue;
                    }
                }
                // A profile inside the face, beside one reaching its edge, is checked as it is
                // alone: on a partial wall, it must not break through another face. A raised one
                // must not run into the rest of the body wherever it ends. On a face with a cut in
                // it no profile runs past the face, so each is checked.
                let inside =
                    segs.iter().all(|s| clear_within(*s, Vec2::new(strip_lo + tol, lo + tol), Vec2::new(strip_hi - tol, hi - tol), tol, &mut 256));
                if (inside || raised || outline.is_some()) && whole.is_none() && meets(body, &cavity, raised)? {
                    return Err(refusal(raised));
                }
                cavities.push(cavity);
            }
            if outline.is_some() && !raised {
                return Ok(EmbossOutcome::Cavities(cavities));
            }
            return Ok(EmbossOutcome::Body(applied(body, cavities, depth)?));
        }
        // The sector over every profile met the body: each profile's own solid, exactly as raised
        // or sunk, must not (so text either side of a post, clear of it, is kept).
        if broad {
            for (footprint, range) in swept_pieces {
                let faces = added.get(range).ok_or_else(|| fail("profile faces"))?;
                let solid = swept(&asm, &selected, footprint, faces, raised).map_err(|_| refusal(raised))?;
                if meets(body, &solid, raised)? {
                    return Err(refusal(raised));
                }
            }
        }
        // An island inside a profile hole cuts that hole's original-radius patch,
        // rather than adding another hole to the already-cut exterior patch.
        for (lp, wire) in footprints {
            let probe = lp.segs.first().ok_or_else(|| fail("empty profile"))?.start();
            let owner = hole_patches
                .iter()
                .filter(|(hole, _)| hole.contains(probe))
                .min_by(|(a, _), (b, _)| a.signed_area().abs().total_cmp(&b.signed_area().abs()))
                .map(|(_, index)| *index)
                .unwrap_or(0);
            base_patches.get_mut(owner).ok_or_else(|| fail("profile ownership"))?.push(wire);
        }
        // History (one operand, the body; profile numbering over `regions`), face by face as
        // gathered: the other faces kept, the wall's pieces left around the footprints (split
        // when the profile's holes leave more than one), then the faces added.
        let pieces = if base_patches.len() > 1 { Change::Split } else { Change::Modified };
        let mut history: Vec<_> = solidcraft_kernel::api::history::kept_except(rec.faces.len(), fi).collect();
        history.extend(std::iter::repeat_n(solidcraft_kernel::api::history::from_face(0, fi, pieces), base_patches.len()));
        history.extend(added_history);
        for (k, loops) in base_patches.into_iter().enumerate() {
            // The face's own parameter box only where it keeps its outer loop.
            let domain = if k == 0 { selected.domain } else { None };
            asm.face(AFace {
                surface: selected.surface.clone(),
                nurbs: selected.nurbs.clone(),
                natural_out: selected.natural_out,
                loops,
                shell: selected.shell,
                domain,
            });
        }
        for f in added {
            asm.face(f);
        }
        let result = solidcraft_kernel::assemble::body_with_history(&asm, body, history)?;
        if !result.validity().is_empty() {
            return Err(fail("rebuilt cylinder is not a closed manifold"));
        }
        Ok(EmbossOutcome::Body(result))
    })
}

/// One full-circumference rectangular band on a complete cylindrical wall, in wall height `y`
/// along `axis`, with the numbered profile segments that bound its lower and upper rims.
struct FullBand {
    y_lo: f64,
    y_hi: f64,
    lo_nums: Vec<usize>,
    hi_nums: Vec<usize>,
}

/// Whether every region in `unoriented` is an axis-aligned rectangular band spanning the whole
/// circumference of radius `r` (within `close_tol`), strictly between endcaps `(lo, hi)` and
/// axially disjoint from every other band. Returns the bands sorted by increasing `y_lo`, or
/// what the first region that is not such a band has against it.
fn full_turn_bands(unoriented: &[Region2], r: f64, lo: f64, hi: f64, tol: f64, close_tol: f64) -> std::result::Result<Vec<FullBand>, NotBand> {
    if unoriented.is_empty() {
        return Err(NotBand::Unknown);
    }
    let turn = std::f64::consts::TAU * r;
    let numbered = solidcraft_math::numbered::number_regions(unoriented);
    let mut bands = Vec::with_capacity(numbered.len());
    for reg in &numbered {
        if !reg.holes.is_empty() {
            return Err(NotBand::Hole);
        }
        if reg.outer.lp.segs.is_empty() {
            return Err(NotBand::Unknown);
        }
        let (mut x_lo, mut x_hi) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut y_lo, mut y_hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for seg in &reg.outer.lp.segs {
            let Seg2::Line { a, b } = *seg else { return Err(NotBand::Curved) };
            x_lo = x_lo.min(a.x).min(b.x);
            x_hi = x_hi.max(a.x).max(b.x);
            y_lo = y_lo.min(a.y).min(b.y);
            y_hi = y_hi.max(a.y).max(b.y);
        }
        if ((x_hi - x_lo) - turn).abs() > close_tol {
            return Err(NotBand::NotFullTurn);
        }
        if !(y_lo > lo + tol && y_hi < hi - tol && y_hi - y_lo > tol) {
            // Between the end faces it is one of no height, which is no rectangle.
            return Err(if y_lo > lo + tol && y_hi < hi - tol { NotBand::NotRectangle } else { NotBand::AtEnd });
        }
        let mut lo_nums = Vec::new();
        let mut hi_nums = Vec::new();
        for (j, seg) in reg.outer.lp.segs.iter().enumerate() {
            let Seg2::Line { a, b } = *seg else { return Err(NotBand::Curved) };
            let on_y_lo = (a.y - y_lo).abs() <= tol && (b.y - y_lo).abs() <= tol;
            let on_y_hi = (a.y - y_hi).abs() <= tol && (b.y - y_hi).abs() <= tol;
            let on_x_lo = (a.x - x_lo).abs() <= tol && (b.x - x_lo).abs() <= tol;
            let on_x_hi = (a.x - x_hi).abs() <= tol && (b.x - x_hi).abs() <= tol;
            if on_y_lo {
                lo_nums.extend_from_slice(reg.outer.numbers(j));
            } else if on_y_hi {
                hi_nums.extend_from_slice(reg.outer.numbers(j));
            } else if !(on_x_lo || on_x_hi) {
                return Err(NotBand::NotRectangle);
            }
        }
        let area_err = (reg.outer.lp.signed_area().abs() - (x_hi - x_lo) * (y_hi - y_lo)).abs();
        if lo_nums.is_empty() || hi_nums.is_empty() || area_err > tol * 2.0 * ((x_hi - x_lo) + (y_hi - y_lo)) {
            return Err(NotBand::NotRectangle);
        }
        bands.push(FullBand { y_lo, y_hi, lo_nums, hi_nums });
    }
    bands.sort_by(|a, b| a.y_lo.total_cmp(&b.y_lo));
    if bands.windows(2).any(|w| w[0].y_hi + 2.0 * tol >= w[1].y_lo) {
        return Err(NotBand::Touching);
    }
    Ok(bands)
}

/// Build closed full-circumference ring ribs or grooves for `bands` on complete cylindrical wall
/// face `fi` of `body`, slicing the wall face axially into ring bands and joining each band's
/// raised or sunk cylinder at `rr` with planar annular side walls.
#[allow(clippy::too_many_arguments)]
fn emboss_full_bands(
    rec: &Brep,
    body: &Body,
    fi: usize,
    o: Vec3,
    axis: Vec3,
    radial: Vec3,
    tangent: Vec3,
    r: f64,
    rr: f64,
    outside: bool,
    raised: bool,
    bands: &[FullBand],
    tol: f64,
) -> Result<EmbossOutcome> {
    let mut asm = Assembly::from_record(rec)?;
    let selected = asm.faces.get_mut(fi).and_then(Option::take).ok_or_else(|| fail("face"))?;
    let [lp] = selected.loops.as_slice() else {
        return Err(fail("full-turn band requires a complete cylindrical wall"));
    };
    if lp.len() != 4 {
        return Err(fail("full-turn band requires a complete cylindrical wall"));
    }
    // Find the two full-circle endcap uses (the other two uses share the seam edge).
    let seam_edge = lp
        .iter()
        .enumerate()
        .find_map(|(i, u)| lp[i + 1..].iter().any(|v| v.edge == u.edge).then_some(u.edge))
        .ok_or_else(|| fail("complete cylindrical wall seam"))?;
    let circles: Vec<AUse> = lp.iter().filter(|u| u.edge != seam_edge).cloned().collect();
    let [c0, c1] = circles.as_slice() else {
        return Err(fail("complete cylindrical wall endcaps"));
    };
    // `wall_frame` sets `tangent = axis × radial` outside and `radial × axis` in a bore, so
    // `radial × tangent` is `+axis` outside and `-axis` in a bore.
    let z_cyl = if outside { axis } else { -axis };
    let height = |p: Vec3| span(solidcraft_geom::Aabb3 { min: p, max: p }, o, z_cyl).0;
    let end_info = |u: &AUse| -> Result<(AUse, u32, Vec3, f64)> {
        let edge = asm.edges.get(u.edge as usize).ok_or_else(|| fail("edge reference"))?;
        if edge.vertices[0] != edge.vertices[1] {
            return Err(fail("complete cylindrical wall circle"));
        }
        let v = edge.vertices[0];
        let p = asm.point(v).ok_or_else(|| fail("vertex reference"))?;
        Ok((AUse { edge: u.edge, forward: u.forward, given: None }, v, p, height(p)))
    };
    let (e0, e1) = (end_info(c0)?, end_info(c1)?);
    let ((use_min, v_min, p_min, h_min), (use_max, v_max, p_max, h_max)) = if e0.3 < e1.3 { (e0, e1) } else { (e1, e0) };
    let a_min = angle(p_min, o, axis, radial, tangent);
    let a_max = angle(p_max, o, axis, radial, tangent);
    if wrap_angle(a_max - a_min).abs() * r > tol * 10.0 {
        return Err(fail("cylinder seam alignment"));
    }
    let unturned = |radius: f64| Surface::Cylinder { frame: Frame { origin: arr(o), x_axis: arr(radial), y_axis: arr(tangent) }, radius };
    let base_cyl = form::turned(&unturned(r), a_min).ok_or_else(|| fail("cylinder frame"))?;
    let cap_cyl = form::turned(&unturned(rr), a_min).ok_or_else(|| fail("cylinder frame"))?;
    let cyl_frame = form::frame_of(&base_cyl).ok_or_else(|| fail("cylinder frame"))?;
    let seam_dir = Vec3::from(cyl_frame.x_axis);
    let cyl_y = Vec3::from(cyl_frame.y_axis);

    // Convert bands from wall height along `axis` to height along `z_cyl`, ordered ascending.
    struct CylBand {
        h_lo: f64,
        h_hi: f64,
        lo_nums: Vec<usize>,
        hi_nums: Vec<usize>,
    }
    let mut ordered: Vec<CylBand> = bands
        .iter()
        .map(|b| {
            if outside {
                CylBand { h_lo: b.y_lo, h_hi: b.y_hi, lo_nums: b.lo_nums.clone(), hi_nums: b.hi_nums.clone() }
            } else {
                CylBand { h_lo: -b.y_hi, h_hi: -b.y_lo, lo_nums: b.hi_nums.clone(), hi_nums: b.lo_nums.clone() }
            }
        })
        .collect();
    ordered.sort_by(|a, b| a.h_lo.total_cmp(&b.h_lo));
    if ordered.iter().any(|b| !(b.h_lo > h_min + tol && b.h_hi < h_max - tol && b.h_hi - b.h_lo > tol))
        || ordered.windows(2).any(|w| w[0].h_hi + 2.0 * tol >= w[1].h_lo)
    {
        return Err(fail(FULL_TURN_AT_END));
    }

    let make_circle = |asm: &mut Assembly, radius: f64, h: f64| -> Result<(u32, u32)> {
        let v = asm.vertex(o + z_cyl * h + seam_dir * radius)?;
        let frame = Frame { origin: arr(o + z_cyl * h), x_axis: arr(seam_dir), y_axis: arr(cyl_y) };
        let e = asm.edge(Curve::Circle { frame, radius }, [0.0, std::f64::consts::TAU], v, v)?;
        Ok((v, e))
    };
    let make_cyl_band = |asm: &mut Assembly, surface: Surface, v_a: u32, use_a: AUse, v_b: u32, use_b: AUse| -> Result<AFace> {
        let seam = asm.line(v_a, v_b)?;
        let lp = vec![use_a, AUse { edge: seam, forward: true, given: None }, use_b, AUse { edge: seam, forward: false, given: None }];
        Ok(AFace { surface, nurbs: None, natural_out: outside, loops: vec![lp], shell: selected.shell, domain: None })
    };
    let make_annulus = |h: f64, up: bool, e_base: u32, e_cap: u32| -> AFace {
        let (e_out, e_in) = if rr > r { (e_cap, e_base) } else { (e_base, e_cap) };
        let v_axis = if up { cyl_y } else { -cyl_y };
        let surface = Surface::Plane { origin: arr(o + z_cyl * h), u_axis: arr(seam_dir), v_axis: arr(v_axis) };
        let outer = vec![AUse { edge: e_out, forward: up, given: None }];
        let inner = vec![AUse { edge: e_in, forward: !up, given: None }];
        AFace { surface, nurbs: None, natural_out: true, loops: vec![outer, inner], shell: selected.shell, domain: None }
    };

    let mut base_faces = Vec::with_capacity(ordered.len() + 1);
    let mut added_faces = Vec::with_capacity(ordered.len() * 3);
    let mut added_history = Vec::with_capacity(ordered.len() * 3);
    let mut prev_v = v_min;
    let mut prev_use = use_min;
    for b in &ordered {
        let (v_base_lo, e_base_lo) = make_circle(&mut asm, r, b.h_lo)?;
        let (v_base_hi, e_base_hi) = make_circle(&mut asm, r, b.h_hi)?;
        let (v_cap_lo, e_cap_lo) = make_circle(&mut asm, rr, b.h_lo)?;
        let (v_cap_hi, e_cap_hi) = make_circle(&mut asm, rr, b.h_hi)?;

        base_faces.push(make_cyl_band(
            &mut asm,
            base_cyl.clone(),
            prev_v,
            prev_use,
            v_base_lo,
            AUse { edge: e_base_lo, forward: !outside, given: None },
        )?);
        added_faces.push(make_annulus(b.h_lo, !raised, e_base_lo, e_cap_lo));
        added_history.push(solidcraft_kernel::api::history::profile(&b.lo_nums));
        added_faces.push(make_annulus(b.h_hi, raised, e_base_hi, e_cap_hi));
        added_history.push(solidcraft_kernel::api::history::profile(&b.hi_nums));
        added_faces.push(make_cyl_band(
            &mut asm,
            cap_cyl.clone(),
            v_cap_lo,
            AUse { edge: e_cap_lo, forward: outside, given: None },
            v_cap_hi,
            AUse { edge: e_cap_hi, forward: !outside, given: None },
        )?);
        added_history.push(solidcraft_kernel::api::history::cap(true));

        prev_v = v_base_hi;
        prev_use = AUse { edge: e_base_hi, forward: outside, given: None };
    }
    base_faces.push(make_cyl_band(&mut asm, base_cyl, prev_v, prev_use, v_max, use_max)?);

    let mut history: Vec<_> = solidcraft_kernel::api::history::kept_except(rec.faces.len(), fi).collect();
    history.extend(std::iter::repeat_n(solidcraft_kernel::api::history::from_face(0, fi, Change::Split), base_faces.len()));
    history.extend(added_history);
    for f in base_faces {
        asm.face(f);
    }
    for f in added_faces {
        asm.face(f);
    }
    let result = solidcraft_kernel::assemble::body_with_history(&asm, body, history)?;
    if !result.validity().is_empty() {
        return Err(fail("rebuilt cylinder is not a closed manifold"));
    }
    Ok(EmbossOutcome::Body(result))
}

/// What a complete cylinder or coaxial sleeve gives the wrap: the heights of its two endcaps
/// along the axis, and across the material the largest bore radius (for an exterior wall) or the
/// smallest outside radius (for a bore).
#[derive(Clone, Copy)]
struct WholeWall {
    lo: f64,
    hi: f64,
    inner: f64,
    outer: f64,
}

/// The body as a complete cylinder or coaxial sleeve round the wall about `axis` through `o` of
/// radius `r`: one shell of at most 16 faces, every face that wall, a coaxial wall across the
/// material, or one of two planar endcaps square to the axis. `None` for any other body (a
/// partial wall).
fn complete_wall(body: &Body, surfaces: &[Option<Surf>], o: Vec3, axis: Vec3, r: f64, outside: bool, tol: f64) -> Option<WholeWall> {
    let topology = body.topology();
    if topology.shell_count() != 1 || topology.face_count() > 16 || topology.edge_count() > 256 {
        return None;
    }
    let mut caps = Vec::new();
    let mut inner: f64 = 0.0;
    let mut outer = f64::INFINITY;
    for s in surfaces {
        match *s {
            Some(Surf::Plane { n, d }) if n.dot(axis).abs() > 1.0 - 1e-8 => caps.push((d - n.dot(o)) / n.dot(axis)),
            Some(Surf::Cylinder { o: co, a: ca, r: cr, convex })
                if ca.dot(axis).abs() > 1.0 - 1e-8 && (co - o - axis * (co - o).dot(axis)).len() < tol * 10.0 =>
            {
                if convex == outside {
                    if (cr - r).abs() > tol * 10.0 {
                        return None;
                    }
                } else if outside {
                    inner = inner.max(cr);
                } else {
                    outer = outer.min(cr);
                }
            }
            _ => return None,
        }
    }
    let [a, b] = caps.as_slice() else { return None };
    Some(WholeWall { lo: a.min(*b), hi: a.max(*b), inner, outer })
}

/// The profiles' segments as [`on_wall`] lays them on the wall. `None` past the profiles'
/// segment budget, or for a segment the wrap below refuses (not finite, too large, not mapped):
/// that check then refuses it.
fn wall_segments(plane: &Plane, regions: &[Region2], s0: f64, z0: f64, tangent: Vec3, axis: Vec3) -> Option<Vec<Seg2>> {
    let mut out = Vec::new();
    for s in regions.iter().flat_map(|reg| std::iter::once(&reg.outer).chain(&reg.holes)).flat_map(|lp| &lp.segs) {
        if out.len() >= 4096 || s.check(1e7).is_err() {
            return None;
        }
        out.push(on_wall(s, plane, s0, z0, tangent, axis)?);
    }
    Some(out)
}

/// For profile segments `segs` (wall coordinates) on a wall face `face` of a whole turn of `body`
/// (a complete cylinder's, a sleeve's, a cup's), whose faces lie on `surfaces` and whose angles are
/// `angles` (from `axes.radial` towards `axes.tangent`): when a segment reaches the face's seam, as
/// the wrap's own check finds it, and the profiles' span overlaps the face's angles and is narrower
/// than the face, the record of the body turned about the axis so the face's angles centre on the
/// span, with the face's angles read again from the turned body (on the span's turn). `None` when
/// the profiles keep clear of the seam, lie off the face's angles or cannot fit between them, when
/// a cylinder of the body is in more than one face, or when a face of the turned body is not on its
/// surface in `surfaces` to `tol` (a cap off square or a wall off the axis by more, or faces
/// numbered afresh): the wrap then goes on, or refuses, as before.
fn turned_clear(
    body: &Body,
    surfaces: &[Option<Surf>],
    face: usize,
    axes: &flat::Axes,
    angles: (f64, f64),
    segs: &[Seg2],
    tol: f64,
) -> Result<Option<(Brep, f64, f64)>> {
    let flat::Axes { o, axis, radial, tangent, r } = *axes;
    let (alo, ahi) = angles;
    let (lo, hi) = (Vec2::new(alo * r + tol, f64::NEG_INFINITY), Vec2::new(ahi * r - tol, f64::INFINITY));
    if segs.iter().all(|s| clear_within(*s, lo, hi, tol, &mut 256)) {
        return Ok(None);
    }
    // The turn moves only seams where each cylinder of the body is one face. A cylinder in
    // several faces (a wall split along its axis) has edges of the design's own between them,
    // which the turn would carry round, and the other pieces with them.
    let cylinders: Vec<(f64, bool)> = surfaces
        .iter()
        .filter_map(|s| match *s {
            Some(Surf::Cylinder { r, convex, .. }) => Some((r, convex)),
            _ => None,
        })
        .collect();
    if cylinders.iter().enumerate().any(|(i, (r, convex))| cylinders[..i].iter().any(|(s, c)| c == convex && (r - s).abs() <= tol)) {
        return Ok(None);
    }
    let (xlo, xhi) = segs.iter().map(seg_box).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), (l, h)| (a.min(l.x), b.max(h.x)));
    if xhi <= alo * r || xlo >= ahi * r || xhi - xlo >= (ahi - alo) * r - 2.0 * tol {
        return Ok(None);
    }
    let centre = 0.5 * (xlo + xhi) / r;
    // A turn about `radial × tangent` carries angles from `radial` towards `tangent`.
    let turned = solidcraft_kernel::transform(body, Vec3::ZERO, o, radial.cross(tangent), centre - 0.5 * (alo + ahi))?;
    let size = body.size();
    let same = |f: usize| match (surfaces.get(f).copied().flatten(), face_surf(&turned, f)) {
        (Some(Surf::Plane { n, d }), Some(Surf::Plane { n: m, d: e })) => (n - m).len() * size + (d - e).abs() <= tol,
        (Some(Surf::Cylinder { o: p, a, r: s, convex }), Some(Surf::Cylinder { o: q, a: b, r: t, convex: c })) => {
            let off = (q - p) - a * (q - p).dot(a);
            convex == c && (s - t).abs() <= tol && a.cross(b).len() * size + off.len() <= tol
        }
        _ => false,
    };
    if brep_face_count(&turned)? != surfaces.len() || !(0..surfaces.len()).all(same) {
        return Ok(None);
    }
    let Some((lo, hi)) = wall_angles(&turned, face, o, axis, radial, tangent) else { return Ok(None) };
    let shift = std::f64::consts::TAU * ((centre - 0.5 * (lo + hi)) / std::f64::consts::TAU).round();
    Ok(Some((record(&turned)?, lo + shift, hi + shift)))
}

/// For sunk profile segments `segs` (wall coordinates) on a wall face `face` of a whole turn with a
/// cut in it, whose angles are `angles` and whose ends `ends`: when they reach past the face's seam,
/// the face's own form turned about the axis so that its angles centre on them, and those angles.
/// Only a cavity is made on that form, so the cut may lie anywhere. `None` when the profiles keep
/// clear of the seam or are as wide as the wall, or when the turned body has its faces in another order.
fn turned_form(
    body: &Body,
    face: usize,
    axes: &flat::Axes,
    angles: (f64, f64),
    ends: (f64, f64),
    segs: &[Seg2],
    tol: f64,
) -> Result<Option<(AFace, f64, f64)>> {
    let flat::Axes { o, axis, radial, tangent, r } = *axes;
    let (alo, ahi) = angles;
    let (lo, hi) = (Vec2::new(alo * r + tol, f64::NEG_INFINITY), Vec2::new(ahi * r - tol, f64::INFINITY));
    if segs.iter().all(|s| clear_within(*s, lo, hi, tol, &mut 256)) {
        return Ok(None);
    }
    let (xlo, xhi) = segs.iter().map(seg_box).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), (l, h)| (a.min(l.x), b.max(h.x)));
    if xhi - xlo >= (ahi - alo) * r - 2.0 * tol {
        return Ok(None);
    }
    let by = cad_geom::cylinder::turn_to_middle([xlo, xhi], r, [alo, ahi]);
    let sense = cad_geom::vector::triple_product(arr(axis), arr(radial), arr(tangent));
    let turned = solidcraft_kernel::transform(body, Vec3::ZERO, o, axis, by.copysign(by * sense))?;
    let same = brep_face_count(&turned)? == brep_face_count(body)?
        && matches!(face_surf(&turned, face), Some(Surf::Cylinder { r: s, .. }) if (s - r).abs() <= tol)
        && face_axial_bounds(&turned, face, o, axis)?.is_some_and(|(a, b)| (a - ends.0).abs() <= tol && (b - ends.1).abs() <= tol);
    if !same {
        return Ok(None);
    }
    let form = Assembly::from_record(&record(&turned)?)?.faces.get_mut(face).and_then(Option::take);
    Ok(form.map(|form| (form, alo + by, ahi + by)))
}

/// `x` brought to (-pi, pi].
fn wrap_angle(x: f64) -> f64 {
    x - std::f64::consts::TAU * (x / std::f64::consts::TAU).round()
}

/// One edge of a wall's boundary in wall coordinates (arc length `x` round the wall, height `y`
/// along the axis). Lines and waves are graphs over `x`, or stand along `y`, so a point's side of
/// any is decided by comparing heights at its `x`; a hull is known only by its box.
#[derive(Clone, Copy, Debug)]
enum WallEdge {
    /// A line along the axis (`a.x == b.x`) or a circle about it (constant height).
    Line(Vec2, Vec2),
    /// The cut of a plane across the wall, an ellipse arc, which unrolls to
    /// `y = zc + p cos(x / r) + q sin(x / r)` from `xa` to `xb` (either order).
    Wave { xa: f64, xb: f64, r: f64, zc: f64, p: f64, q: f64 },
    /// Any other curve (a round's edge, another cylinder's cut) from `a` to `b`, which the wrap
    /// cannot follow: only the box from `lo` to `hi` that holds it, and its ends, are known. A
    /// point outside the box is on the same side of it as of the chord from `a` to `b`, so it is
    /// placed by that chord; a profile that reaches the box is refused.
    Hull { a: Vec2, b: Vec2, lo: Vec2, hi: Vec2 },
}

impl WallEdge {
    /// The height at `x`: a hull's chord's, which places only points outside its box.
    fn height(&self, x: f64) -> f64 {
        match *self {
            Self::Line(a, b) | Self::Hull { a, b, .. } => a.y + (b.y - a.y) * (x - a.x) / (b.x - a.x),
            Self::Wave { r, zc, p, q, .. } => zc + p * (x / r).det_cos() + q * (x / r).det_sin(),
        }
    }
    fn xs(&self) -> (f64, f64) {
        let (a, b) = match *self {
            Self::Line(a, b) | Self::Hull { a, b, .. } => (a.x, b.x),
            Self::Wave { xa, xb, .. } => (xa, xb),
        };
        (a.min(b), a.max(b))
    }
    fn shifted(&self, dx: f64) -> Self {
        let d = Vec2::new(dx, 0.0);
        match *self {
            Self::Line(a, b) => Self::Line(a + d, b + d),
            // The height repeats every turn, so only the ends move.
            Self::Wave { xa, xb, r, zc, p, q } => Self::Wave { xa: xa + dx, xb: xb + dx, r, zc, p, q },
            Self::Hull { a, b, lo, hi } => Self::Hull { a: a + d, b: b + d, lo: lo + d, hi: hi + d },
        }
    }
    /// A box round the edge, exact: a wave's extremes are where its derivative is zero.
    fn bounds(&self) -> (Vec2, Vec2) {
        match *self {
            Self::Line(a, b) => (Vec2::new(a.x.min(b.x), a.y.min(b.y)), Vec2::new(a.x.max(b.x), a.y.max(b.y))),
            Self::Wave { xa, xb, r, zc, p, q } => {
                let [lo, hi, zl, zh] = wall::wave_bounds(xa, xb, r, zc, p, q);
                (Vec2::new(lo, zl), Vec2::new(hi, zh))
            }
            Self::Hull { lo, hi, .. } => (lo, hi),
        }
    }
    /// Whether the edge is an end of the wall: a circle about the axis at the height `lo` or
    /// `hi` of the face's ends, to `tol`.
    fn is_end(&self, lo: f64, hi: f64, tol: f64) -> bool {
        let at = |y: f64, height: f64| y >= height - tol && y <= height + tol;
        matches!(*self, Self::Line(a, b) if at(a.y, b.y) && (at(a.y, lo) || at(a.y, hi)))
    }
    /// The point the edge starts at.
    fn start(&self) -> Vec2 {
        match *self {
            Self::Line(a, _) | Self::Hull { a, .. } => a,
            Self::Wave { xa, .. } => Vec2::new(xa, self.height(xa)),
        }
    }
    /// Whether `p` is in the edge's box, to `tol`: true only for a hull, whose side `p` is on
    /// is then not known.
    fn boxes(&self, p: Vec2, tol: f64) -> bool {
        matches!(*self, Self::Hull { lo, hi, .. } if p.x >= lo.x - tol && p.x <= hi.x + tol && p.y >= lo.y - tol && p.y <= hi.y + tol)
    }
    /// The edge cut in two at the middle of its `x`; a hull, known only by its box, is not cut.
    fn halves(&self) -> (Self, Self) {
        match *self {
            Self::Line(a, b) => {
                let m = Vec2::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
                (Self::Line(a, m), Self::Line(m, b))
            }
            Self::Wave { xa, xb, r, zc, p, q } => {
                let m = (xa + xb) / 2.0;
                (Self::Wave { xa, xb: m, r, zc, p, q }, Self::Wave { xa: m, xb, r, zc, p, q })
            }
            Self::Hull { .. } => (*self, *self),
        }
    }
    /// Whether segment `s` crosses the edge or comes within `tol` of it: boxes halved, as
    /// [`segs_meet`] does, so the answer is exact to `tol` and out of `budget` halvings it is
    /// "meets". For a hull, whether `s` comes within `tol` of its box.
    fn meets(&self, s: Seg2, tol: f64, budget: &mut usize) -> bool {
        match *self {
            Self::Line(a, b) => return segs_meet(s, Seg2::Line { a, b }, tol, budget),
            Self::Hull { lo, hi, .. } => return reaches_box(s, lo, hi, tol, budget),
            Self::Wave { .. } => {}
        }
        let ((sl, sh), (el, eh)) = (seg_box(&s), self.bounds());
        if sl.x > eh.x + tol || el.x > sh.x + tol || sl.y > eh.y + tol || el.y > sh.y + tol {
            return false;
        }
        let (ss, es) = ((sh - sl).len(), (eh - el).len());
        if ss <= tol && es <= tol {
            return true;
        }
        if *budget == 0 {
            return true;
        }
        *budget -= 1;
        if ss >= es {
            let (a, b) = s.split_half();
            self.meets(a, tol, budget) || self.meets(b, tol, budget)
        } else {
            let (a, b) = self.halves();
            a.meets(s, tol, budget) || b.meets(s, tol, budget)
        }
    }
}

/// A loop of a wall's boundary.
#[derive(Clone, Debug)]
struct WallLoop {
    edges: Vec<WallEdge>,
}

impl WallLoop {
    fn shifted(&self, dx: f64) -> Self {
        Self { edges: self.edges.iter().map(|e| e.shifted(dx)).collect() }
    }
    /// Whether `p` is inside: a vertical ray up from it crosses an odd number of edges. `None`
    /// when `p` is in the box of a hull (to `tol`), which the ray may cross any number of times.
    /// Outside its box the ray crosses a hull an odd number of times exactly when it crosses its
    /// chord: above the box not at all, beside it not at all, and below it when its ends lie
    /// either side of the ray.
    fn contains(&self, p: Vec2, tol: f64) -> Option<bool> {
        if self.edges.iter().any(|e| e.boxes(p, tol)) {
            return None;
        }
        let crossed = self
            .edges
            .iter()
            .filter(|e| {
                let (lo, hi) = e.xs();
                lo <= p.x && p.x < hi && e.height(p.x) > p.y
            })
            .count();
        Some(crossed % 2 == 1)
    }
}

/// Whether segment `s` comes within `tol` of the box from `lo` to `hi`: its [`seg_box`] does, and
/// is under `tol` across or inside the box, or a half of it does (halved exactly, as in
/// [`segs_meet`]). Out of `budget` halvings it answers that it does, which refuses the profile.
fn reaches_box(s: Seg2, lo: Vec2, hi: Vec2, tol: f64, budget: &mut usize) -> bool {
    let (sl, sh) = seg_box(&s);
    if sl.x > hi.x + tol || sh.x < lo.x - tol || sl.y > hi.y + tol || sh.y < lo.y - tol {
        return false;
    }
    let inside = sl.x >= lo.x - tol && sh.x <= hi.x + tol && sl.y >= lo.y - tol && sh.y <= hi.y + tol;
    if inside || (sh - sl).len() <= tol || *budget == 0 {
        return true;
    }
    *budget -= 1;
    let (a, b) = s.split_half();
    reaches_box(a, lo, hi, tol, budget) || reaches_box(b, lo, hi, tol, budget)
}

/// Face `face`'s boundary in wall coordinates (arc length round the wall from `radial` towards
/// `tangent`, height along the axis from `o`), one loop per loop with the angle followed
/// continuously round it, so a seam used twice closes it. Exact for the edges a cut leaves on a
/// wall: a line along the axis, a circle about it, and the ellipse of a plane across it (kept as
/// the cosine it unrolls to, not as chords). Any other spline or polyline is kept as a box that
/// holds it, in pieces ([`hull_pieces`]), so a profile clear of the box can still be wrapped. Any other
/// edge, or a boundary that winds round the axis, is refused with the reason.
#[allow(clippy::too_many_arguments)]
fn wall_outline(
    body: &Body,
    face: usize,
    o: Vec3,
    axis: Vec3,
    radial: Vec3,
    tangent: Vec3,
    r: f64,
    tol: f64,
) -> std::result::Result<Vec<WallLoop>, String> {
    let topology = body.topology();
    let loops = topology.face_loops(face).ok_or("face")?;
    let height = |p: Vec3| (p - o).dot(axis);
    let mut out = Vec::new();
    for lp in &loops {
        let TopoLoop::Edges(edges) = lp else { return Err("the wall has a pole in it".into()) };
        if edges.len() > 4096 {
            return Err("the wall's boundary is too detailed".into());
        }
        let mut points: Vec<Vec2> = Vec::new();
        // For each point, the cosine its edge to the next unrolls to, if it is not a line.
        let mut waves: Vec<Option<[f64; 3]>> = Vec::new();
        // For each point, the box round its edge to the next, if that edge is kept only as a box.
        let mut hulls: Vec<Option<(Vec2, Vec2)>> = Vec::new();
        let mut first = None;
        let mut running: Option<f64> = None;
        for &(edge, forward) in edges {
            let e = body.edge_exact(edge as usize).ok_or("edge")?;
            let [v0, v1] = topology.edge_vertices(edge as usize).ok_or("edge")?;
            let (va, vb) = if forward { (v0, v1) } else { (v1, v0) };
            let pa = body.vertex_point(va as usize).ok_or("vertex")?;
            let pb = body.vertex_point(vb as usize).ok_or("vertex")?;
            let at = angle(pa, o, axis, radial, tangent);
            let start = match running {
                Some(t) => t + wrap_angle(at - t),
                None => at,
            };
            let mut wave = None;
            let sweep = match &e.curve {
                Curve::Line { .. } => {
                    if !wall::line_along_axis(pa, pb, axis, tol).map_err(str::to_string)? {
                        return Err("the wall is bounded by an edge that is neither along the axis nor round it".into());
                    }
                    0.0
                }
                Curve::Circle { .. } | Curve::Ellipse { .. } => {
                    match &e.curve {
                        Curve::Circle { frame, radius } => {
                            if !wall::circle_round_axis(
                                Vec3::from(frame.origin),
                                Vec3::from(frame.x_axis),
                                Vec3::from(frame.y_axis),
                                *radius,
                                o,
                                axis,
                                r,
                            ) {
                                return Err("the wall is bounded by an edge that is neither along the axis nor round it".into());
                            }
                        }
                        Curve::Ellipse { frame, radii } => wave = Some(ellipse_on_wall(frame, *radii, o, axis, radial, tangent, r)?),
                        _ => {}
                    }
                    curve_point(&e.curve, 0.0).map_err(|_| "edge curve".to_string())?;
                    let ev = |t: f64| curve_point(&e.curve, t).ok().flatten();
                    let [t0, t1] = solidcraft_kernel::curves::curve_interval(&e.curve, e.form.as_ref(), e.interval).ok_or("edge interval")?;
                    let n = 16;
                    let mut sum = 0.0;
                    let mut prev = angle(ev(t0).ok_or("edge point")?, o, axis, radial, tangent);
                    for k in 1..=n {
                        let t = t0 + (t1 - t0) * f64::from(k) / f64::from(n);
                        let a = angle(ev(t).ok_or("edge point")?, o, axis, radial, tangent);
                        sum += wrap_angle(a - prev);
                        prev = a;
                    }
                    if forward { sum } else { -sum }
                }
                curve => {
                    let [t0, t1] = solidcraft_kernel::curves::curve_interval(curve, e.form.as_ref(), e.interval).ok_or("edge interval")?;
                    let pieces = hull_pieces(curve, [t0, t1], forward, [pa, pb], o, axis, radial, tangent)?;
                    if pieces.len() + points.len() > 4096 {
                        return Err("the wall's boundary is too detailed".into());
                    }
                    if first.is_none() {
                        first = Some(start);
                    }
                    let mut at = start;
                    for Piece { from, to, hull } in &pieces {
                        let [alo, ahi, hlo, hhi] = hull_round_axis(hull, o, axis, radial, tangent, at).ok_or("edge hull")?;
                        points.push(Vec2::new(at * r, height(*from)));
                        waves.push(None);
                        hulls.push(Some((Vec2::new(alo * r, hlo), Vec2::new(ahi * r, hhi))));
                        // The piece stays in its wedge, under a half turn wide and holding `at`, so
                        // it turns by exactly where its end is in that wedge.
                        at += wrap_angle(angle(*to, o, axis, radial, tangent) - at);
                    }
                    running = Some(at);
                    continue;
                }
            };
            if first.is_none() {
                first = Some(start);
            }
            points.push(Vec2::new(start * r, height(pa)));
            waves.push(wave);
            hulls.push(None);
            running = Some(start + sweep);
        }
        let (Some(f0), Some(end)) = (first, running) else { return Err("an empty loop".into()) };
        if (end - f0).abs() > 1e-6 {
            return Err("the wall has no seam: its boundary winds round the axis".into());
        }
        let n = points.len();
        let mut edges = Vec::new();
        for i in 0..n {
            let (Some(&a), Some(&c)) = (points.get(i), points.get((i + 1) % n)) else { continue };
            if let Some((lo, hi)) = hulls.get(i).copied().flatten() {
                // Kept even with both ends at one point: a closed curve may be one piece.
                edges.push(WallEdge::Hull { a, b: c, lo, hi });
                continue;
            }
            match waves.get(i).copied().flatten() {
                Some([zc, p, q]) => {
                    let edge = WallEdge::Wave { xa: a.x, xb: c.x, r, zc, p, q };
                    // The cosine must run through both ends of its edge, or it is not this edge's.
                    let miss = (edge.height(a.x) - a.y).abs().max((edge.height(c.x) - c.y).abs());
                    if miss > 1e-6 * (1.0 + r) + tol {
                        return Err("the wall is bounded by an ellipse that does not lie on it".into());
                    }
                    if (c.x - a.x).abs() > 0.0 {
                        edges.push(edge);
                    }
                }
                None if a.dist(c) > 0.0 => edges.push(WallEdge::Line(a, c)),
                None => {}
            }
        }
        // Lines and waves close a loop with three edges at least; a curve kept as a box may alone.
        if edges.len() < 3 && !edges.iter().any(|e| matches!(e, WallEdge::Hull { .. })) {
            return Err("a degenerate wall boundary".into());
        }
        out.push(WallLoop { edges });
    }
    // Each loop starts at its own first point's angle, so a hole's loop can come out a whole turn
    // from the outer loop's run (the widest: a seam's loop spans the whole turn). The wall repeats
    // every turn, so each other loop is moved by the whole turns that put its middle in the
    // widest loop's span.
    let span = |l: &WallLoop| {
        l.edges.iter().map(WallEdge::bounds).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (bl, bh)| (lo.min(bl.x), hi.max(bh.x)))
    };
    let widest = out.iter().map(span).enumerate().max_by(|(_, a), (_, b)| (a.1 - a.0).total_cmp(&(b.1 - b.0)));
    if let Some((w, (olo, ohi))) = widest {
        let turn = std::f64::consts::TAU * r;
        for (i, l) in out.iter_mut().enumerate() {
            let (lo, hi) = span(l);
            let k = (0.5 * ((olo + ohi) - (lo + hi)) / turn).round();
            if i != w && k.is_finite() && k != 0.0 {
                *l = l.shifted(k * turn);
            }
        }
    }
    Ok(out)
}

/// The angles a wall face of any shape spans about the axis, seen from `radial`: those of all the
/// loops of its [`wall_outline`]. A curve the outline keeps as a box counts with its
/// whole box, so the span is never too narrow. `None` where the outline cannot be read.
#[allow(clippy::too_many_arguments)]
fn outline_angles(body: &Body, face: usize, o: Vec3, axis: Vec3, radial: Vec3, tangent: Vec3, r: f64, tol: f64) -> Option<(f64, f64)> {
    let loops = wall_outline(body, face, o, axis, radial, tangent, r, tol).ok()?;
    let bounds = loops.iter().flat_map(|l| l.edges.iter().map(WallEdge::bounds));
    let (lo, hi) = bounds.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (bl, bh)| (lo.min(bl.x), hi.max(bh.x)));
    (lo <= hi).then_some((lo / r, hi / r))
}

/// [`cad_geom::cylinder::hull_round_axis`] on the kernel's points.
fn hull_round_axis(points: &[Vec3], o: Vec3, axis: Vec3, radial: Vec3, tangent: Vec3, near: f64) -> Option<[f64; 4]> {
    let points: Vec<[f64; 3]> = points.iter().map(|&p| p.into()).collect();
    cad_geom::cylinder::hull_round_axis(&points, o.into(), axis.into(), radial.into(), tangent.into(), near)
}

/// One piece of an edge the wrap cannot follow, from `from` to `to` (curve points, the edge's
/// own ends at its ends), with points whose convex hull holds it.
struct Piece {
    from: Vec3,
    to: Vec3,
    hull: Vec<Vec3>,
}

/// The most pieces [`hull_pieces`] cuts one edge into.
const MAX_HULL_PIECES: usize = 4096;

/// The edge on `curve` over `span` of its parameter, run `forward` or back from `ends[0]` to
/// `ends[1]`, cut into pieces each held by the hull of its control points and less than a half
/// turn round the axis ([`hull_round_axis`]): the curve's Bézier pieces (a polyline's
/// segments, a B-spline's or a NURBS's spans), trimmed to `span` and halved (de Casteljau)
/// where one still turns too far. A Bézier curve with positive weights lies in the hull of its
/// control points. Refused, with the reason, for any other curve (the leader of an intersection
/// is only near it) or a piece that does not get narrow enough.
#[allow(clippy::too_many_arguments)]
fn hull_pieces(
    curve: &Curve,
    span: [f64; 2],
    forward: bool,
    ends: [Vec3; 2],
    o: Vec3,
    axis: Vec3,
    radial: Vec3,
    tangent: Vec3,
) -> std::result::Result<Vec<Piece>, String> {
    use solidcraft_geom::bspline::{HPoint, NurbsCurve, bezier_segment};
    let cannot = || {
        "the wall is bounded by a curved cut that cannot be wrapped yet (only edges along the axis, round it and a plane's cut across it can)"
            .to_string()
    };
    let (knots, ctrl): (Vec<f64>, Vec<HPoint>) = match curve {
        // A polyline is the B-spline of degree one through its points.
        Curve::Polyline { points } => {
            let n = points.len();
            let knots = std::iter::once(0.0).chain((0..n).map(|i| i as f64)).chain(std::iter::once(n.saturating_sub(1) as f64)).collect();
            (knots, points.iter().map(|&p| HPoint::weighted(Vec3::from(p), 1.0)).collect())
        }
        Curve::Spline { knots, points } => (knots.clone(), points.iter().map(|&p| HPoint::weighted(Vec3::from(p), 1.0)).collect()),
        Curve::RationalSpline { knots, homogeneous } => (knots.clone(), homogeneous.iter().map(|&[x, y, z, w]| HPoint { x, y, z, w }).collect()),
        _ => return Err(cannot()),
    };
    let degree = knots.len().checked_sub(ctrl.len() + 1).ok_or_else(cannot)?;
    let nurbs = NurbsCurve::from_homogeneous(degree, knots, &ctrl).map_err(|_| cannot())?;
    let [t0, t1] = span;
    let mut beziers: Vec<Vec<HPoint>> = Vec::new();
    for piece in nurbs.pieces().map_err(|_| cannot())? {
        let [a, b] = piece.span();
        let (lo, hi) = (a.max(t0), b.min(t1));
        if !(lo < hi) {
            continue;
        }
        let ctrl: Vec<HPoint> = piece.ctrl().collect();
        beziers.push(if lo > a || hi < b { bezier_segment(&ctrl, (lo - a) / (b - a), (hi - a) / (b - a)).map_err(|_| cannot())? } else { ctrl });
    }
    if beziers.is_empty() {
        return Err(cannot());
    }
    if !forward {
        beziers.reverse();
        beziers.iter_mut().for_each(|c| c.reverse());
    }
    let mut out: Vec<Piece> = Vec::new();
    // Each Bézier piece and the halves it is cut into, last first so they come out in order.
    let mut todo: Vec<(Vec<HPoint>, u32)> = beziers.into_iter().rev().map(|c| (c, 0)).collect();
    while let Some((c, depth)) = todo.pop() {
        if out.len() + todo.len() >= MAX_HULL_PIECES {
            return Err("the wall's boundary is too detailed".into());
        }
        let hull: Vec<Vec3> = c.iter().map(|h| h.project()).collect::<Option<_>>().ok_or_else(cannot)?;
        let (Some(&first), Some(&last)) = (hull.first(), hull.last()) else { return Err(cannot()) };
        let from = if out.is_empty() { ends[0] } else { first };
        let to = if todo.is_empty() { ends[1] } else { last };
        // The edge's own ends join the next edges; their gap to the curve is in the hull too.
        let mut held = hull;
        held.extend([from, to]);
        let near = angle(from, o, axis, radial, tangent);
        if hull_round_axis(&held, o, axis, radial, tangent, near).is_some() {
            out.push(Piece { from, to, hull: held });
            continue;
        }
        if depth >= 16 {
            return Err(cannot());
        }
        let (left, right) = cad_geom::bezier::split(&c, 0.5);
        todo.push((right, depth + 1));
        todo.push((left, depth + 1));
    }
    Ok(out)
}

/// The cosine `[zc, p, q]` (`y = zc + p cos φ + q sin φ`, φ the angle round the wall) that the
/// ellipse `frame`, `radii` on a wall of radius `r` unrolls to. Such an ellipse projects along
/// the axis to the wall's circle, so its parameter is `cos t = (a xr cos φ + a xt sin φ) / r`,
/// `sin t = (b yr cos φ + b yt sin φ) / r` (x, y the frame's axes in the wall's `radial`,
/// `tangent` directions) and its height `zc + a xz cos t + b yz sin t` follows. Refused if the
/// ellipse is not centred on the axis or does not project to that circle.
fn ellipse_on_wall(
    frame: &Frame,
    radii: [f64; 2],
    o: Vec3,
    axis: Vec3,
    radial: Vec3,
    tangent: Vec3,
    r: f64,
) -> std::result::Result<[f64; 3], String> {
    wall::ellipse_on_wall(Vec3::from(frame.origin), Vec3::from(frame.x_axis), Vec3::from(frame.y_axis), radii, o, axis, radial, tangent, r)
        .ok_or_else(|| "the wall is bounded by an ellipse that is not a plane's cut across it".to_string())
}

/// Whether wall point `p` is on the face whose loops are `loops` (the first the outer loop):
/// `None` when that turns on a loop's side `p` is in the box of a curve of (see
/// [`WallLoop::contains`]).
fn on_face(loops: &[WallLoop], p: Vec2, tol: f64) -> Option<bool> {
    let (outer, holes) = loops.split_first()?;
    if !outer.contains(p, tol)? {
        return Some(false);
    }
    let mut decided = Some(true);
    for h in holes {
        match h.contains(p, tol) {
            Some(true) => return Some(false),
            Some(false) => {}
            None => decided = None,
        }
    }
    decided
}

/// The turns of the wall tried for a point, as whole turns: the wall repeats every `tau r` round.
const TURNS: [f64; 5] = [0.0, -1.0, 1.0, -2.0, 2.0];

/// The whole turns of the wall (as a number) to move the face's polygons by so `p` is on it, if
/// any.
fn holds(loops: &[WallLoop], p: Vec2, r: f64, tol: f64) -> Option<f64> {
    TURNS.into_iter().find(|k| on_face(loops, Vec2::new(p.x - k * std::f64::consts::TAU * r, p.y), tol) == Some(true))
}

/// The face's `loops` moved by `turn` whole turns of a wall of radius `r`.
fn on_turn(loops: &[WallLoop], turn: f64, r: f64) -> Vec<WallLoop> {
    loops.iter().map(|l| l.shifted(turn * std::f64::consts::TAU * r)).collect()
}

/// The whole turns of the wall, as [`holds`], on which `p` is in the box of a curve of the face's
/// boundary that decides whether it is on the face, if any.
fn undecided(loops: &[WallLoop], p: Vec2, r: f64, tol: f64) -> Option<f64> {
    TURNS.into_iter().find(|k| on_face(loops, Vec2::new(p.x - k * std::f64::consts::TAU * r, p.y), tol).is_none())
}

/// Whether profile `region` runs over an edge of a cut in the wall whose loops are `loops`, from
/// height `lo` to `hi`, or has one inside it: an edge that is not an end of the wall. Of a curve the
/// wrap cannot follow only the box is known, so a profile in that box is taken to be over it.
fn over_cut(loops: &[WallLoop], region: &Region2, (lo, hi): (f64, f64), tol: f64) -> bool {
    loops
        .iter()
        .flat_map(|l| &l.edges)
        .filter(|edge| !edge.is_end(lo, hi, tol))
        .any(|edge| region.loops().flat_map(|l| &l.segs).any(|s| edge.meets(*s, tol, &mut 256)) || scan::region_contains(region, edge.start()))
}

/// How far from a cut's edge a point that names the wall is taken, in millimetres, where it can be.
const OFF_A_CUT: f64 = 0.01;

/// A point of the profile segments `segs` on the face whose loops are `loops`, between the heights
/// `lo` and `hi`, however narrow the strip is that a cut leaves of them: a piece whose middle is not
/// there is halved where an edge of a cut meets it, and dropped where none does, the longest pieces
/// first. `None` once [`MOST_PIECES`] are looked at. A point [`clear_of_cuts`] is taken where there is
/// one.
fn point_on_wall(loops: &[WallLoop], segs: impl Iterator<Item = Seg2>, (lo, hi): (f64, f64), tol: f64) -> Option<Vec2> {
    let mut pieces: std::collections::VecDeque<Seg2> = segs.collect();
    let mut beside = None;
    for _ in 0..MOST_PIECES {
        let Some(piece) = pieces.pop_front() else { break };
        let middle = piece.point_at(0.5);
        if middle.y > lo + tol && middle.y < hi - tol && on_face(loops, middle, tol) == Some(true) {
            if clear_of_cuts(loops, middle, (lo, hi), tol) {
                return Some(middle);
            }
            beside = beside.or(Some(middle));
        }
        let mut cuts = loops.iter().flat_map(|l| &l.edges).filter(|edge| !edge.is_end(lo, hi, tol));
        if piece.length() > tol && cuts.any(|edge| edge.meets(piece, tol, &mut 256)) {
            pieces.extend(<[Seg2; 2]>::from(piece.split_half()));
        }
    }
    beside
}

/// Whether wall point `p` stands off every edge of a cut in the wall, by [`OFF_A_CUT`]: a point on
/// such an edge is on the cut's face as well, and would name that one as readily as the wall.
fn clear_of_cuts(loops: &[WallLoop], p: Vec2, (lo, hi): (f64, f64), tol: f64) -> bool {
    let cross = cad_geom::cylinder::cross_at([p.x, p.y], OFF_A_CUT).map(|ends| {
        let [a, b] = ends.map(|[x, y]| Vec2::new(x, y));
        Seg2::Line { a, b }
    });
    !loops.iter().flat_map(|l| &l.edges).filter(|edge| !edge.is_end(lo, hi, tol)).any(|edge| cross.iter().any(|s| edge.meets(*s, tol, &mut 256)))
}

/// Whether wall face `face` is a rectangle in angle and height: one loop of four uses, two arcs
/// of circles square to `axis` (each at one height) and two lines (along the axis on a cylinder),
/// or a whole turn's two circles and its seam used twice. Its angles are then [`wall_angles`] and
/// its heights [`face_axial_bounds`].
fn rectangular_wall(body: &Body, face: usize, axis: Vec3) -> bool {
    let Some(loops) = body.topology().face_loops(face) else { return false };
    let [TopoLoop::Edges(edges)] = loops.as_slice() else { return false };
    if edges.len() != 4 {
        return false;
    }
    let mut arcs = 0;
    for (edge, _) in edges {
        match body.edge_exact(*edge as usize).map(|e| e.curve).as_ref() {
            Some(Curve::Line { .. }) => {}
            Some(Curve::Circle { frame, .. }) => {
                let z = Vec3::from(frame.x_axis).cross(Vec3::from(frame.y_axis));
                if z.dot(axis).abs() < 1.0 - 1e-9 {
                    return false;
                }
                arcs += 1;
            }
            _ => return false,
        }
    }
    arcs == 2
}

/// The solid the mapped profiles raise or sink, enlarged to their box: the annular sector between
/// the wall's radius `r` and the cap's `rr` over the profiles' angles and heights (the boxes of
/// their outer loops), from the wall itself: it meets the body along the wall, which the exact
/// booleans of [`meets`] take as contact, not overlap.
fn wall_sector(o: Vec3, axis: Vec3, radial: Vec3, tangent: Vec3, r: f64, rr: f64, mapped: &[Region2]) -> Result<Body> {
    let mut boxes = mapped.iter().flat_map(|m| &m.outer.segs).map(seg_box);
    let first = boxes.next().ok_or_else(|| fail("empty profile"))?;
    let (lo, hi) = boxes.fold(first, |(l, h), (bl, bh)| (Vec2::new(l.x.min(bl.x), l.y.min(bl.y)), Vec2::new(h.x.max(bh.x), h.y.max(bh.y))));
    let (inner, outer) = (r.min(rr), r.max(rr));
    let (t0, t1) = (lo.x / r, hi.x / r);
    let at = |rho: f64, t: f64| Vec2::new(rho * t.det_cos(), rho * t.det_sin());
    let ring = Loop2 {
        segs: vec![
            Seg2::Arc { center: Vec2::ZERO, radius: outer, start: t0, sweep: t1 - t0 },
            Seg2::Line { a: at(outer, t1), b: at(inner, t1) },
            Seg2::Arc { center: Vec2::ZERO, radius: inner, start: t1, sweep: t0 - t1 },
            Seg2::Line { a: at(inner, t0), b: at(outer, t0) },
        ],
    };
    let plane = Plane::new(o + axis * lo.y, radial, tangent).ok_or_else(|| fail("sector frame"))?;
    let h = hi.y - lo.y;
    let (a, b) = if plane.normal().dot(axis) > 0.0 { (0.0, h) } else { (-h, 0.0) };
    solidcraft_kernel::extrude(&plane, &[Region2 { outer: ring, holes: vec![] }], a, b)?.into_iter().next().ok_or_else(|| fail("sector"))
}

/// On a partial wall the rest of the body is anything: raised material must not run into it and
/// sunk material must not break out of it. Whether `solid`, standing on the wall, does: raised,
/// it shares volume with the body; sunk, part of it lies outside the body. Both are exact
/// booleans; touching along the wall is neither.
fn meets(body: &Body, solid: &Body, raised: bool) -> Result<bool> {
    Ok(if raised {
        solidcraft_kernel::boolean(body, solid, solidcraft_kernel::BoolOp::Intersect)?.is_some()
    } else {
        solidcraft_kernel::boolean(solid, body, solidcraft_kernel::BoolOp::Cut)?.is_some()
    })
}

/// The refusal of a profile that [`meets`] the rest of the body.
fn refusal(raised: bool) -> KernelError {
    if raised {
        fail("the raised profile runs into another part of the body")
    } else {
        fail("the sunk profile breaks through another face of the body")
    }
}

/// The solid one profile raises or sinks, from the emboss's own pieces in `asm`: its footprint on
/// the wall face `selected` (its loops as the wall's pieces use them), its side walls and its cap
/// (`faces`, as the result has them). Raised, those bound the material added; sunk, the cavity,
/// so the solid is turned inside out.
fn swept(asm: &Assembly, selected: &AFace, footprint: Vec<Vec<AUse>>, faces: &[AFace], raised: bool) -> Result<Body> {
    let mut a = asm.clone();
    a.faces.fill(None);
    // The footprint faces away from the material it bounds, as the wall's pieces face away from
    // the body: the other side of the wall's surface.
    a.face(AFace {
        surface: selected.surface.clone(),
        nurbs: selected.nurbs.clone(),
        natural_out: !selected.natural_out,
        loops: footprint,
        shell: selected.shell,
        domain: None,
    });
    for f in faces {
        a.face(f.clone());
    }
    if !raised {
        for f in a.faces.iter_mut().flatten() {
            f.natural_out = !f.natural_out;
            f.loops = f.loops.iter().map(|l| reversed(l)).collect();
        }
    }
    let solid = solidcraft_kernel::assemble::body(&a)?;
    if !solid.validity().is_empty() {
        return Err(fail("a profile's solid is not closed"));
    }
    Ok(solid)
}

/// A loop's uses the other way round.
fn reversed(l: &[AUse]) -> Vec<AUse> {
    l.iter().rev().map(|u| AUse { edge: u.edge, forward: !u.forward, given: u.given.clone() }).collect()
}

/// The wall a profile wraps onto: its axis, the sketch's radial and tangent directions there,
/// and its radius.
struct Wrap {
    o: Vec3,
    axis: Vec3,
    radial: Vec3,
    tangent: Vec3,
    r: f64,
    /// The wall face's own frame, which the arcs at its radius are labelled on.
    label: Option<Frame>,
    tol: f64,
    /// How far a fitted edge or side wall may stray from the true wrap.
    fit: f64,
    /// Where the wall face's form puts a wrapped point, when its label has a frame.
    wall_form: Option<OnForm>,
    /// Where the cap's form (on its own frame, [`Wrap::cylinder`]) puts a wrapped point.
    cap_form: OnForm,
    /// The spans fitted edges and pcurves may still take ([`MAX_TOTAL_SPANS`]).
    spans: std::cell::Cell<usize>,
}

/// How a cylinder's form parameterises the wall: wrapped coordinates (arc length `s` at the
/// wall's radius `r`, height `z`) lie at the angle `delta + sigma s / r` from where the form's
/// arcs start, and at the form's v `v0 + vk z`. The form's u is `u0 + k` times that angle's
/// parameter on arcs of `phi` each ([`OnForm::param`]): `phi` is a quarter turn on its frame's
/// quarter grid ([`form::param`]; quarters 1 long on [`form::surface`]'s forms, `r π/2` on a
/// primitive's), or less on a form laid on the face's own arcs from where it starts
/// (`form::surface_on_own_arcs`, as a face rebuilt by Repair Part, #12029). On a `swapped` form
/// the arcs run along the face's v and the axis along its u (an extruded hole's wall, #16923):
/// the u and v above are then the face's v and u.
#[derive(Clone, Copy, Debug)]
struct OnForm {
    delta: f64,
    sigma: f64,
    u0: f64,
    k: f64,
    phi: f64,
    /// The angle the form's arcs cover, from `delta`'s zero.
    span: f64,
    v0: f64,
    vk: f64,
    /// The arcs run along the face's v, the axis along its u.
    swapped: bool,
}

/// A quarter turn: the arcs of a form on its frame's quarter grid.
const QUARTER: f64 = std::f64::consts::FRAC_PI_2;

impl OnForm {
    /// The form of a cylinder labelled on `frame`, about the wall's axis.
    fn of(frame: &Frame, o: Vec3, axis: Vec3, radial: Vec3, tangent: Vec3) -> Option<OnForm> {
        let (fo, fx, fy) = (Vec3::from(frame.origin), Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
        let fz = fx.cross(fy).normalized()?;
        if fz.dot(axis).abs() < 1.0 - 1e-9 {
            return None;
        }
        Some(OnForm {
            delta: radial.dot(fy).det_atan2(radial.dot(fx)),
            sigma: fz.dot(radial.cross(tangent)).signum(),
            u0: 0.0,
            k: 1.0,
            phi: QUARTER,
            span: std::f64::consts::TAU,
            v0: (o - fo).dot(fz),
            vk: axis.dot(fz),
            swapped: false,
        })
    }

    /// The same, on the face form `nurbs` labelled on `frame` ([`OnForm::on`]): its ring of arcs
    /// looked for along the form's u first, then along its v (a `swapped` form, as an extruded
    /// hole's wall has, #16923).
    fn on_face(self, nurbs: &Surface, frame: &Frame, o: Vec3, axis: Vec3) -> Option<OnForm> {
        let Surface::RationalSpline { u_knots, v_knots, .. } = nurbs else { return None };
        self.on(nurbs, u_knots, v_knots, false, frame, o, axis).or_else(|| self.on(nurbs, v_knots, u_knots, true, frame, o, axis))
    }

    /// The same, on the face form `nurbs` labelled on `frame`, a ring of equal arcs round the
    /// wall's axis through `o`: its arcs as long as its first knot interval and as wide as the
    /// angle that interval turns through, starting where its first knot lies on the frame, its v
    /// read off along the axis. [`Wrap::check_wall_form`] confirms it. The ring runs along
    /// `u_knots` and the axis along `v_knots`: the form's own u and v, or (`swapped`) its v and u.
    #[allow(clippy::too_many_arguments)]
    fn on(self, nurbs: &Surface, u_knots: &[f64], v_knots: &[f64], swapped: bool, frame: &Frame, o: Vec3, axis: Vec3) -> Option<OnForm> {
        let (&u0, &u1, &v_lo, &v_hi) = (u_knots.first()?, u_knots.last()?, v_knots.first()?, v_knots.last()?);
        let next = *u_knots.iter().find(|x| **x > u0)?;
        let k = next - u0;
        // Every arc as long as the first.
        let mut breaks: Vec<f64> = u_knots.to_vec();
        breaks.dedup();
        if breaks.windows(2).any(|w| ((w[1] - w[0]) - k).abs() > 1e-9 * k.abs().max(1.0)) {
            return None;
        }
        let point = |[u, v]: [f64; 2]| solidcraft_kernel::evaluate::surface_at(nurbs, if swapped { [v, u] } else { [u, v] }).ok().flatten();
        let mid = 0.5 * (v_lo + v_hi);
        let (fo, fx, fy) = (Vec3::from(frame.origin), Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
        let angle = |p: Vec3| (p - fo).dot(fy).det_atan2((p - fo).dot(fx));
        let start = angle(point([u0, mid])?);
        let mut phi = (angle(point([next, mid])?) - start).rem_euclid(std::f64::consts::TAU);
        if (phi - QUARTER).abs() <= 1e-9 {
            phi = QUARTER;
        }
        let (h_lo, h_hi) = ((point([u0, v_lo])? - o).dot(axis), (point([u0, v_hi])? - o).dot(axis));
        let vk = (v_hi - v_lo) / (h_hi - h_lo);
        let v0 = v_lo - h_lo * vk;
        if !(phi > 1e-6 && phi <= QUARTER && k > 0.0 && vk.is_finite() && v0.is_finite()) {
            return None;
        }
        Some(OnForm { delta: self.delta - start, u0, k, phi, span: (u1 - u0) / k * phi, v0, vk, swapped, ..self })
    }

    /// The face's own `[u, v]` for the form's ring parameter `u` and axis parameter `v`.
    fn face_uv(&self, u: f64, v: f64) -> [f64; 2] {
        if self.swapped { [v, u] } else { [u, v] }
    }

    /// Whether the form is on its frame's quarter grid.
    fn on_grid(&self) -> bool {
        self.phi == QUARTER
    }

    /// The same with the angle at the profile's first coordinate `x` (a wall of radius `r`)
    /// within half a turn of the middle of the form's arcs, so a form on the face's own arcs,
    /// short of a turn, takes the profile's angles on its own range (a whole turn's quarter grid
    /// takes them a turn round as they are; one short of a turn, as a round's, does not).
    fn centred(self, x: f64, r: f64) -> OnForm {
        let tau = std::f64::consts::TAU;
        if self.on_grid() && self.span >= tau * (1.0 - 1e-9) {
            return self;
        }
        let turns = ((0.5 * self.span - (self.delta + self.sigma * x / r)) / tau).round();
        OnForm { delta: self.delta + turns * tau, ..self }
    }

    /// The form parameter (in arcs) at angle `theta` from where the arcs start: on an arc of
    /// sweep φ, `tan(ψ/2 − φ/4) = tan(φ/4)(2t − 1)`; [`form::param`] on the quarter grid.
    fn param(&self, theta: f64) -> f64 {
        if self.on_grid() {
            return form::param(theta);
        }
        let j = (theta / self.phi + 1e-12).floor();
        let psi = (theta - j * self.phi).clamp(0.0, self.phi);
        j + 0.5 * ((0.5 * psi - 0.25 * self.phi).det_tan() / (0.25 * self.phi).det_tan() + 1.0)
    }

    /// The parameter's rate of change with the angle at `theta`: `sec²(ψ/2 − φ/4) / (4 tan(φ/4))`,
    /// the same at both ends of an arc (so the parameter is C1 across them; its second derivative
    /// is not).
    fn rate(&self, theta: f64) -> f64 {
        if self.on_grid() {
            return param_rate(theta);
        }
        let j = (theta / self.phi + 1e-12).floor();
        let psi = (theta - j * self.phi).clamp(0.0, self.phi);
        let c = (0.5 * psi - 0.25 * self.phi).det_cos();
        1.0 / (4.0 * (0.25 * self.phi).det_tan() * c * c)
    }

    /// Bounds on the parameter's derivatives 1 to 4 with the angle, within an arc: those of
    /// `tan(x) / (2 tan(φ/4)) / 2^k` at `|x| = φ/4`, where each is largest ([`PARAM_BOUNDS`] on
    /// the quarter grid). With `T = tan(φ/4)` and `S = 1 + T²`: tan' = S, tan'' = 2ST,
    /// tan''' = 2S² + 4ST², tan'''' = 16S²T + 8ST³.
    fn bounds(&self) -> [f64; 4] {
        if self.on_grid() {
            return PARAM_BOUNDS;
        }
        let t = (0.25 * self.phi).det_tan();
        let s = 1.0 + t * t;
        // Rounded up a part in a million, as PARAM_BOUNDS are.
        [s / (4.0 * t), 0.25 * s, (2.0 * s * s + 4.0 * s * t * t) / (16.0 * t), 0.25 * (2.0 * s * s + s * t * t)].map(|g| g * (1.0 + 1e-6))
    }

    /// The most the angle changes per unit of the parameter: `4 tan(φ/4)`, at an arc's middle.
    fn angle_rate(&self) -> f64 {
        if self.on_grid() { ANGLE_RATE } else { 4.0 * (0.25 * self.phi).det_tan() }
    }
}

/// tan(π/8): the quarter arcs' parameter is `tan((ψ − π/4)/2) = tan(π/8)(2u − 1)`.
const TAN_PI_8: f64 = 0.414_213_562_373_095_03;

/// The form parameter's rate of change with the angle at `theta` ([`form::param`]): on its
/// quarter, `sec²(ψ/2 − π/8) / (4 tan(π/8))`, the same at both ends of a quarter (so the
/// parameter is C1 across quarter lines; its second derivative is not).
fn param_rate(theta: f64) -> f64 {
    let quarter = std::f64::consts::FRAC_PI_2;
    let q = (theta / quarter + 1e-12).floor();
    let psi = (theta - q * quarter).clamp(0.0, quarter);
    let c = (0.5 * psi - std::f64::consts::FRAC_PI_8).det_cos();
    1.0 / (4.0 * TAN_PI_8 * c * c)
}

/// Bounds on the form parameter's derivatives 1 to 4 with the angle, within a quarter: those of
/// `tan(x)/(2 tan(π/8)) / 2^k` at `|x| = π/8`, where each is largest.
const PARAM_BOUNDS: [f64; 4] = [std::f64::consts::FRAC_1_SQRT_2, 0.292_894, 0.535_535, 0.736_549];

/// The most the angle changes per unit of the form parameter: `4 tan(π/8)`, at a quarter's middle.
const ANGLE_RATE: f64 = 4.0 * TAN_PI_8;

/// The parameters in (0, 1) where segment `seg`'s first coordinate is `x`: exactly for a line
/// and an arc, by halving the Bernstein form (polynomial, or a conic's numerator less `x` times
/// its denominator) to 1e-13 for the rest.
fn crossings(seg: &Seg2, x: f64) -> Vec<f64> {
    let mut out = Vec::new();
    match *seg {
        Seg2::Line { a, b } => {
            if (b.x - a.x).abs() > 0.0 {
                out.push((x - a.x) / (b.x - a.x));
            }
        }
        Seg2::Arc { center, radius, start, sweep } => {
            let k = (x - center.x) / radius;
            if k.abs() <= 1.0 && sweep != 0.0 {
                let phi = k.det_acos();
                let tau = std::f64::consts::TAU;
                let (lo, hi) = if sweep > 0.0 { (start, start + sweep) } else { (start + sweep, start) };
                for base in [phi, -phi] {
                    let mut m = ((lo - base) / tau).floor();
                    while base + m * tau <= hi && out.len() < 8 {
                        out.push((base + m * tau - start) / sweep);
                        m += 1.0;
                    }
                }
            }
        }
        Seg2::Cubic { p0, p1, p2, p3 } => bernstein_roots(&[p0.x - x, p1.x - x, p2.x - x, p3.x - x], 0.0, 1.0, &mut 4096, &mut out),
        Seg2::Bezier { n, ref p } => {
            let c: Vec<f64> = p.iter().take(usize::from(n) + 1).map(|q| q.x - x).collect();
            bernstein_roots(&c, 0.0, 1.0, &mut 4096, &mut out)
        }
        Seg2::Conic { a, apex, b, w } => bernstein_roots(&[a.x - x, w * (apex.x - x), b.x - x], 0.0, 1.0, &mut 4096, &mut out),
    }
    out.retain(|t| t.is_finite() && *t > 1e-12 && *t < 1.0 - 1e-12);
    out
}

/// The roots in (`lo`, `hi`) of the polynomial with Bernstein coefficients `c` there, by halving
/// wherever the coefficients change sign, to 1e-13 (or out of `budget` halvings).
fn bernstein_roots(c: &[f64], lo: f64, hi: f64, budget: &mut usize, out: &mut Vec<f64>) {
    if c.iter().all(|x| *x > 0.0) || c.iter().all(|x| *x < 0.0) || c.is_empty() {
        return;
    }
    if hi - lo < 1e-13 || *budget == 0 {
        let t = 0.5 * (lo + hi);
        if out.last().is_none_or(|l| t - l > 1e-10) {
            out.push(t);
        }
        return;
    }
    *budget -= 1;
    // de Casteljau at the middle: the left half's coefficients are the first of each row, the
    // right half's the last, read back.
    let mut row = c.to_vec();
    let (mut left, mut right) = (vec![0.0; c.len()], vec![0.0; c.len()]);
    for k in 0..c.len() {
        if let (Some(l), Some(f)) = (left.get_mut(k), row.first()) {
            *l = *f;
        }
        if let (Some(r), Some(b)) = (right.get_mut(c.len() - 1 - k), row.last()) {
            *r = *b;
        }
        row = row.windows(2).map(|w| 0.5 * (w[0] + w[1])).collect();
    }
    let mid = 0.5 * (lo + hi);
    bernstein_roots(&left, lo, mid, budget, out);
    bernstein_roots(&right, mid, hi, budget, out);
}

impl Wrap {
    /// The wrap round the cylindrical face `face` about `axes`. `middle` is the first coordinate of the
    /// footprint's middle, which a form on the face's own arcs takes the angles about; `None` where
    /// the face's form is not used.
    fn on(face: &AFace, axes: &flat::Axes, middle: Option<f64>, tol: f64, fit: f64) -> Wrap {
        let flat::Axes { o, axis, radial, tangent, r } = *axes;
        // The footprint's arcs lie on the wall face and are labelled on its frame, so their NURBS
        // forms run on the face's own quarter grid and their pcurves there are exact.
        let label = form::frame_of(&face.surface);
        // Curved and slanted edges, and their pcurves, are fitted within `fit` each: a quarter of
        // the body's tolerance.
        let wall_form = label.as_ref().and_then(|f| OnForm::of(f, o, axis, radial, tangent));
        let wall_form = wall_form.zip(face.nurbs.as_deref()).zip(label.as_ref()).and_then(|((on, n), f)| on.on_face(n, f, o, axis));
        let cap_form = OnForm {
            delta: 0.0,
            sigma: 1.0,
            u0: 0.0,
            k: 1.0,
            phi: QUARTER,
            span: std::f64::consts::TAU,
            v0: 0.0,
            vk: cad_geom::vector::triple_product(arr(axis), arr(radial), arr(tangent)),
            swapped: false,
        };
        Wrap {
            o,
            axis,
            radial,
            tangent,
            r,
            label,
            tol,
            fit,
            wall_form: wall_form.zip(middle).map(|(w, x)| w.centred(x, r)),
            cap_form,
            spans: std::cell::Cell::new(MAX_TOTAL_SPANS),
        }
    }

    /// The point at wrapped profile coordinates `p` (arc length at the wall, height) at `radius`.
    fn at(&self, p: Vec2, radius: f64) -> Vec3 {
        let t = p.x / self.r;
        self.o + self.axis * p.y + (self.radial * t.det_cos() + self.tangent * t.det_sin()) * radius
    }

    /// The wall's cylinder at `radius` (its angle measured from the sketch's radial).
    fn cylinder(&self, radius: f64) -> Surface {
        self.cylinder_at(radius, 0.0)
    }

    /// The wall's cylinder at `radius`, with its frame turned by `turn` radians about the axis
    /// (from `radial` towards `tangent`).
    fn cylinder_at(&self, radius: f64, turn: f64) -> Surface {
        let base = Surface::Cylinder { frame: Frame { origin: arr(self.o), x_axis: arr(self.radial), y_axis: arr(self.tangent) }, radius };
        if turn == 0.0 { base } else { form::turned(&base, turn).unwrap_or(base) }
    }

    /// The cap cylinder's frame turned by `turn` radians about the axis from `radial` towards
    /// `tangent`.
    fn cap_frame(&self, turn: f64) -> Frame {
        form::frame_of(&self.cylinder_at(self.r, turn)).unwrap_or(Frame { origin: arr(self.o), x_axis: arr(self.radial), y_axis: arr(self.tangent) })
    }

    /// Angle (radians from `self.radial` towards `self.tangent`) to turn the cap cylinder's frame
    /// so its NURBS form over `region` spans at most four quarters. Zero when the unturned frame
    /// already does with margin for boundary projection rounding.
    fn cap_turn(&self, region: &Region2, rr: f64) -> f64 {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for seg in region.loops().flat_map(|l| &l.segs) {
            let (l, h) = seg_box(seg);
            lo = lo.min(l.x);
            hi = hi.max(h.x);
        }
        if !(lo.is_finite() && hi.is_finite() && lo < hi) {
            return 0.0;
        }
        let (a0, a1) = (lo / self.r, hi / self.r);
        let margin = if region.loops().flat_map(|l| &l.segs).any(|seg| !self.exact(seg)) {
            ((self.tol * 100.0) / self.r).min(0.5 * (std::f64::consts::TAU * (1.0 - 1e-8) - (a1 - a0))).max(0.0)
        } else {
            ((self.tol / self.r).max(1e-6)).min(0.25 * (std::f64::consts::TAU - (a1 - a0)).max(0.0))
        };
        let domain = [[a0 - margin, a1 + margin], [0.0, 1.0]];
        if form::turn_quarters(&self.cylinder(rr), domain, 0.0).is_some_and(|q| q <= 4) { 0.0 } else { 0.5 * (a0 + a1) - std::f64::consts::PI }
    }

    /// The cap of profile `reg` at `rr`, bounded by `loops`.
    fn cap(&self, reg: &NumberedRegion, rr: f64, cap_turn: f64, loops: Vec<Vec<AUse>>, natural_out: bool, shell: usize) -> Result<AFace> {
        // A cap bounded by fitted edges carries their fitted pcurves, so it is put on its form
        // here (the cap's frame's quarter grid, as the pcurves are) over the region's box.
        let (nurbs, domain) = if reg.loops().flat_map(|l| &l.lp.segs).any(|seg| !self.exact(seg)) {
            let (n, d) = self.cap_form_turned(&reg.region(), rr, cap_turn)?;
            (Some(n.into()), Some(d))
        } else {
            (None, None)
        };
        Ok(AFace { surface: self.cylinder_at(rr, cap_turn), nurbs, natural_out, loops, shell, domain })
    }

    /// An edge from vertex `a` at `p` to vertex `b` at `q` (wrapped coordinates) at `radius`:
    /// an arc about the axis where the segment runs round the wall, else a line along it. The
    /// use that runs from `a` to `b`.
    fn edge(&self, asm: &mut Assembly, a: u32, b: u32, p: Vec2, q: Vec2, radius: f64, frame_label: Option<&Frame>) -> Result<AUse> {
        if (q.x - p.x).abs() <= 1e-10 {
            return Ok(AUse { edge: asm.line(a, b)?, forward: true, given: None });
        }
        let frame = Frame { origin: arr(self.o + self.axis * p.y), x_axis: arr(self.radial), y_axis: arr(self.tangent) };
        let (ta, tb) = (p.x / self.r, q.x / self.r);
        let forward = ta < tb;
        let (interval, ends) = if forward { ([ta, tb], (a, b)) } else { ([tb, ta], (b, a)) };
        let circle = Curve::Circle { frame, radius };
        let (circle, interval) = match frame_label {
            Some(label) => form::on_frame(&circle, interval, label, self.tol).unwrap_or((circle, interval)),
            None => (circle, interval),
        };
        Ok(AUse { edge: asm.edge(circle, interval, ends.0, ends.1)?, forward, given: None })
    }

    /// A profile loop wrapped onto the wall: its footprint at the wall's radius and its cap's
    /// loop at `rr`, both running as the loop does, and one side wall per segment between them
    /// (each loop seen from outside the body). A segment along the axis or round the wall keeps
    /// its exact line or arc and a planar wall where [`Wrap::exact`] allows (unless the wall's
    /// form, as read, runs on arcs other than a quarter turn); any other is fitted
    /// ([`Wrap::fitted`]).
    fn wrapped_loop(&self, asm: &mut Assembly, lp: &Loop2, rr: f64, shell: usize, cap_turn: f64) -> Result<(Vec<AUse>, Vec<AUse>, Vec<AFace>)> {
        let corners: Vec<Vec2> = lp.segs.iter().map(Seg2::start).collect();
        let base: Vec<u32> = corners.iter().map(|p| asm.vertex(self.at(*p, self.r))).collect::<std::result::Result<_, AssemblyError>>()?;
        let top: Vec<u32> = corners.iter().map(|p| asm.vertex(self.at(*p, rr))).collect::<std::result::Result<_, AssemblyError>>()?;
        let radial: Vec<u32> = base.iter().zip(&top).map(|(a, b)| asm.line(*a, *b)).collect::<std::result::Result<_, AssemblyError>>()?;
        let n = corners.len();
        let (mut be, mut te, mut walls) = (Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n));
        for (i, seg) in lp.segs.iter().enumerate() {
            let j = (i + 1) % n;
            let (Some(&p), Some(&q), Some(&ba), Some(&bb), Some(&ta), Some(&tb), Some(&ra), Some(&rb)) =
                (corners.get(i), corners.get(j), base.get(i), base.get(j), top.get(i), top.get(j), radial.get(i), radial.get(j))
            else {
                return Err(fail("loop topology"));
            };
            let (eb, et, wall) = if self.exact(seg) {
                self.exact_piece(asm, p, q, rr, [ba, bb, ta, tb, ra, rb], shell, cap_turn)?
            } else {
                self.fitted(asm, seg, q, rr, [ba, bb, ta, tb, ra, rb], shell, cap_turn)?
            };
            walls.push(wall);
            be.push(eb);
            te.push(et);
        }
        Ok((be, te, walls))
    }

    /// The wrap of a segment from `p` to `q` along the axis or round the wall (wall coordinates)
    /// with its exact edges and its planar side wall; `v` as in [`Wrap::fitted`].
    #[allow(clippy::too_many_arguments)]
    fn exact_piece(&self, asm: &mut Assembly, p: Vec2, q: Vec2, rr: f64, v: [u32; 6], shell: usize, cap_turn: f64) -> Result<(AUse, AUse, AFace)> {
        let [ba, bb, ta, tb, ra, rb] = v;
        let eb = self.edge(asm, ba, bb, p, q, self.r, self.label.as_ref())?;
        let cap_label = (cap_turn != 0.0).then(|| self.cap_frame(cap_turn));
        let et = self.edge(asm, ta, tb, p, q, rr, cap_label.as_ref())?;
        // The wall's plane, its natural normal along the loop's turning: out of the
        // material whether the cap is raised or sunk.
        let mid = (p + q) * 0.5;
        let ring = [self.at(p, self.r), self.at(mid, self.r), self.at(q, self.r), self.at(q, rr), self.at(mid, rr), self.at(p, rr)];
        let normal = newell(&ring).ok_or_else(|| fail("a wall of no area"))?;
        let u = (ring[2] - ring[0]).normalized().ok_or_else(|| fail("a wall of no width"))?;
        let u = (u - normal * u.dot(normal)).normalized().ok_or_else(|| fail("a wall of no width"))?;
        let surface = Surface::Plane { origin: arr(ring[0]), u_axis: arr(u), v_axis: arr(normal.cross(u)) };
        let lp = vec![
            eb.clone(),
            AUse { edge: rb, forward: true, given: None },
            AUse { edge: et.edge, forward: !et.forward, given: None },
            AUse { edge: ra, forward: false, given: None },
        ];
        Ok((eb, et, AFace { surface, nurbs: None, natural_out: true, loops: vec![lp], shell, domain: None }))
    }

    /// Take `n` spans from the emboss's budget, or refuse it as too detailed.
    fn take_spans(&self, n: usize) -> Result<()> {
        let left = self.spans.get().checked_sub(n).ok_or_else(|| fail("the profiles are too detailed to wrap"))?;
        self.spans.set(left);
        Ok(())
    }

    /// Whether segment `seg` (wall coordinates) wraps exactly: a line along the axis or round
    /// the wall, unless the wall's form was read ([`OnForm::on`]) with arcs other than a quarter
    /// turn (a circle labelled on the frame then does not share the form's parameter). Any other
    /// is fitted, with its pcurves.
    fn exact(&self, seg: &Seg2) -> bool {
        let d = seg.end() - seg.start();
        matches!(seg, Seg2::Line { .. }) && (d.x.abs() <= self.tol || d.y.abs() <= self.tol) && self.wall_form.is_none_or(|w| w.on_grid())
    }

    /// That the wall face's form is the one [`OnForm`] describes, at the start of the fitted
    /// segment `seg`: its pcurves are fitted on that form.
    fn check_wall_form(&self, selected: &AFace, seg: Option<&Seg2>) -> Result<()> {
        let refuse = || fail("the wall's surface form is not one of equal circular arcs");
        let (Some(on), Some(nurbs), Some(seg)) = (self.wall_form, selected.nurbs.as_deref(), seg) else { return Err(refuse()) };
        let c = seg.start();
        let (mut u, v) = (on.u0 + on.k * on.param(on.delta + on.sigma * c.x / self.r), on.v0 + on.vk * c.y);
        // Onto the face's own turn of a form on the quarter grid (four quarters to a turn); a
        // form on the face's own arcs is short of a turn and its angles are already centred on it.
        if on.on_grid()
            && let Some(domain) = selected.domain
        {
            // the ring's own range: the face's v range on a swapped form
            let u0 = domain[usize::from(on.swapped)][0];
            u -= ((u - u0) / (4.0 * on.k)).floor() * 4.0 * on.k;
        }
        let hit = solidcraft_kernel::evaluate::surface_at(nurbs, on.face_uv(u, v)).map_err(|_| refuse())?.ok_or_else(refuse)?;
        if hit.dist(self.at(c, self.r)) > self.fit {
            return Err(refuse());
        }
        Ok(())
    }

    /// The cap's form over region `region`'s box (wall coordinates) at `rr`, and its domain.
    fn cap_form(&self, region: &Region2, rr: f64) -> Result<(Surface, [[f64; 2]; 2])> {
        self.cap_form_turned(region, rr, 0.0)
    }

    fn cap_form_turned(&self, region: &Region2, rr: f64, turn: f64) -> Result<(Surface, [[f64; 2]; 2])> {
        let (mut lo, mut hi) = (Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
        for seg in region.loops().flat_map(|l| &l.segs) {
            let (l, h) = seg_box(seg);
            lo = Vec2::new(lo.x.min(l.x), lo.y.min(l.y));
            hi = Vec2::new(hi.x.max(h.x), hi.y.max(h.y));
        }
        let pad = self.tol * 100.0;
        let on = self.cap_form;
        let (v0, v1) = (on.v0 + on.vk * lo.y, on.v0 + on.vk * hi.y);
        // The angle padding keeps the domain short of a whole turn: a padded domain of a turn
        // would take the form of a whole turn from the quarter its padded start lies in, which
        // can end before the boundary's own angles (a footprint near a whole turn).
        let (a0, a1) = (lo.x / self.r - turn, hi.x / self.r - turn);
        let pad_u = (pad / self.r).min(0.5 * (std::f64::consts::TAU * (1.0 - 1e-8) - (a1 - a0)));
        if pad_u.is_nan() || pad_u <= 0.0 {
            return Err(fail("profile wraps a whole turn"));
        }
        let domain = [[a0 - pad_u, a1 + pad_u], [v0.min(v1) - pad, v0.max(v1) + pad]];
        form::surface(&self.cylinder_at(rr, turn), domain).ok_or_else(|| fail("cap form"))
    }

    /// The pcurve of the wrap of segment `seg` (ending at the next corner `q`) on the form `on`
    /// of a cylinder of `radius`, in the edge's parameter t in [0, 1] (the segment's own): the
    /// cubic Hermite spline through the form parameters and their rates at breaks that include
    /// every end of the form's arcs it crosses (where the parameter is only C1), with enough breaks
    /// between them that it lifts within `fit` of the wrap. Lifted, an error `du` in u moves at
    /// most `radius · 4tan(φ/4) · du` (arcs of φ, [`OnForm::angle_rate`]) and one in v as much; the parameter's fourth derivative
    /// in t is bounded from [`PARAM_BOUNDS`] and the segment's [`derivative_bounds`] by Faà di
    /// Bruno's formula, as in [`fit_spans`].
    fn pcurve(&self, seg: &Seg2, q: Vec2, on: OnForm, radius: f64) -> Result<Curve2> {
        let b = derivative_bounds(seg).ok_or_else(|| fail("a profile curve whose shape cannot be bounded"))?;
        let across = across_bounds(seg).ok_or_else(|| fail("a profile curve whose shape cannot be bounded"))?;
        let th: Vec<f64> = across.iter().map(|x| x / self.r).collect();
        let (Some(&t1), Some(&t2), Some(&t3), Some(&t4)) = (th.first(), th.get(1), th.get(2), th.get(3)) else { return Err(fail("bounds")) };
        let [g1, g2, g3, g4] = on.bounds();
        let u4 = g1 * t4 + g2 * (4.0 * t1 * t3 + 3.0 * t2 * t2) + 6.0 * g3 * t1 * t1 * t2 + g4 * t1.det_powi(4);
        let m = radius * on.angle_rate() * u4 + b[3];
        let room = self.fit - seg.end().dist(q) * (radius / self.r).max(1.0);
        if room.is_nan() || room <= 0.0 {
            return Err(fail("a profile curve is too detailed to wrap"));
        }
        // The arcs' ends the segment crosses, as values of its first coordinate.
        let (lo, hi) = seg_box(seg);
        let quarter = on.phi;
        let angle = |x: f64| on.delta + on.sigma * x / self.r;
        let (a0, a1) = (angle(lo.x).min(angle(hi.x)), angle(lo.x).max(angle(hi.x)));
        let mut cuts = vec![0.0, 1.0];
        let mut k = (a0 / quarter).ceil();
        while k * quarter <= a1 && cuts.len() < 64 {
            cuts.extend(crossings(seg, (k * quarter - on.delta) * self.r / on.sigma));
            k += 1.0;
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-10);
        let mut breaks = vec![0.0];
        for w in cuts.windows(2) {
            let (a, z) = (w[0], w[1]);
            let n = ((z - a) * (3f64.sqrt() * m / (384.0 * room)).det_powf(0.25)).ceil().max(1.0);
            if !n.is_finite() || n > MAX_SPANS as f64 {
                return Err(fail("a profile curve is too detailed to wrap"));
            }
            let n = n as usize;
            breaks.extend((1..=n).map(|i| if i == n { z } else { a + (z - a) * i as f64 / n as f64 }));
        }
        self.take_spans(breaks.len())?;
        let mut knots = vec![0.0; 4];
        let mut points: Vec<[f64; 2]> = Vec::with_capacity(2 * breaks.len());
        let last = breaks.len() - 1;
        for (i, &t) in breaks.iter().enumerate() {
            let c = if i == last { q } else { seg.point_at(t) };
            let d = seg.derivative(t);
            let theta = angle(c.x);
            let (u, du) = (on.u0 + on.k * on.param(theta), on.k * on.rate(theta) * on.sigma * d.x / self.r);
            let (v, dv) = (on.v0 + on.vk * c.y, on.vk * d.y);
            if ![u, du, v, dv].iter().all(|x| x.is_finite()) {
                return Err(fail("a profile curve that does not evaluate"));
            }
            let before = i.checked_sub(1).and_then(|k| breaks.get(k)).map_or(0.0, |b| (t - b) / 3.0);
            let after = breaks.get(i + 1).map_or(0.0, |b| (b - t) / 3.0);
            if i > 0 {
                points.push(on.face_uv(u - du * before, v - dv * before));
            }
            if i == 0 || i == last {
                points.push(on.face_uv(u, v));
            }
            if i < last {
                points.push(on.face_uv(u + du * after, v + dv * after));
                if i > 0 {
                    knots.extend([t, t]);
                }
            }
        }
        knots.extend([1.0; 4]);
        Ok(Curve2::Spline { knots, points })
    }

    /// The wrap of a curved or slanted segment `seg` (wall coordinates; it ends at the next
    /// corner `q`): its base edge on the wall, a cubic B-spline through the wrap's points and
    /// tangents at even steps (Hermite, so C1 with double knots), with enough steps that it
    /// strays at most `fit` from the wrap ([`fit_spans`]); its top edge, the base's control points
    /// moved out radially to `rr`, which is the wrap at `rr` within `fit` too (the move is affine
    /// and scales errors by at most `max(1, rr / r)`, which the fit allows for); and the side wall
    /// between them, the ruled spline surface through both, whose ends are the radial edges.
    /// `v` holds the base corners, the top corners and the radial edges at the start and end.
    /// Every use on the side wall carries its exact pcurve (u along the segment, v from base to
    /// top).
    #[allow(clippy::too_many_arguments)]
    fn fitted(&self, asm: &mut Assembly, seg: &Seg2, q: Vec2, rr: f64, v: [u32; 6], shell: usize, cap_turn: f64) -> Result<(AUse, AUse, AFace)> {
        let [ba, bb, ta, tb, ra, rb] = v;
        let scale = (rr / self.r).max(1.0);
        // Where the next corner is not exactly where this segment ends, the spline goes to the
        // corner: the gap counts against the fit.
        let room = self.fit / scale - seg.end().dist(q);
        let bounds = derivative_bounds(seg).ok_or_else(|| fail("a profile curve whose shape cannot be bounded"))?;
        let across = across_bounds(seg).ok_or_else(|| fail("a profile curve whose shape cannot be bounded"))?;
        let n = fit_spans(bounds, across, self.r, room).ok_or_else(|| fail("a profile curve is too detailed to wrap"))?;
        self.take_spans(n)?;
        let h = 1.0 / n as f64;
        // The B-spline's control points: each span's Bézier points, the point shared by two
        // spans left out (the double knot puts it halfway between its neighbours, where it is).
        let mut knots = vec![0.0; 4];
        let mut lower: Vec<Vec3> = Vec::with_capacity(2 * n + 2);
        for i in 0..=n {
            let t = i as f64 * h;
            let c = if i == n { q } else { seg.point_at(t) };
            let d = seg.derivative(t);
            if !c.is_finite() || !d.is_finite() {
                return Err(fail("a profile curve that does not evaluate"));
            }
            let w = self.at(c, self.r);
            let theta = c.x / self.r;
            let dw = (self.axis * d.y + (self.tangent * theta.det_cos() - self.radial * theta.det_sin()) * d.x) * (h / 3.0);
            if i == 0 {
                lower.extend([w, w + dw]);
            } else if i == n {
                lower.extend([w - dw, w]);
            } else {
                lower.extend([w - dw, w + dw]);
                knots.extend([t, t]);
            }
        }
        knots.extend([1.0; 4]);
        let (Some(pa), Some(pb), Some(qa), Some(qb)) = (asm.point(ba), asm.point(bb), asm.point(ta), asm.point(tb)) else {
            return Err(fail("vertex reference"));
        };
        let out = |p: Vec3| {
            let along = self.axis * (p - self.o).dot(self.axis);
            self.o + along + (p - self.o - along) * (rr / self.r)
        };
        let mut upper: Vec<Vec3> = lower.iter().map(|p| out(*p)).collect();
        // The ends are the corners' vertices exactly.
        for (row, a, b) in [(&mut lower, pa, pb), (&mut upper, qa, qb)] {
            if let Some(first) = row.first_mut() {
                *first = a;
            }
            if let Some(last) = row.last_mut() {
                *last = b;
            }
        }
        let spline = |row: &[Vec3]| Curve::Spline { knots: knots.clone(), points: row.iter().map(|p| arr(*p)).collect() };
        let eb = asm.edge(spline(&lower), [0.0, 1.0], ba, bb)?;
        let et = asm.edge(spline(&upper), [0.0, 1.0], ta, tb)?;
        let surface = Surface::Spline {
            u_knots: knots.clone(),
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: lower.iter().zip(&upper).map(|(a, b)| vec![arr(*a), arr(*b)]).collect(),
        };
        let line = |a: [f64; 2], b: [f64; 2]| Some(Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![a, b] }.into());
        let lp = vec![
            AUse { edge: eb, forward: true, given: line([0.0, 0.0], [1.0, 0.0]) },
            AUse { edge: rb, forward: true, given: line([1.0, 0.0], [1.0, 1.0]) },
            AUse { edge: et, forward: false, given: line([0.0, 1.0], [1.0, 1.0]) },
            AUse { edge: ra, forward: false, given: line([0.0, 0.0], [0.0, 1.0]) },
        ];
        let face = AFace { surface, nurbs: None, natural_out: true, loops: vec![lp], shell, domain: None };
        let on_wall = self.wall_form.ok_or_else(|| fail("the wall's surface form is not one of equal circular arcs"))?;
        let below = self.pcurve(seg, q, on_wall, self.r)?;
        let cap_on_form = OnForm { delta: self.cap_form.delta - cap_turn, ..self.cap_form };
        let above = self.pcurve(seg, q, cap_on_form, rr)?;
        Ok((AUse { edge: eb, forward: true, given: Some(below.into()) }, AUse { edge: et, forward: true, given: Some(above.into()) }, face))
    }
}

/// The most cubic spans one fitted edge or pcurve takes, and all of one emboss's together: past
/// them a profile is refused as too detailed rather than built slowly.
const MAX_SPANS: usize = 512;
const MAX_TOTAL_SPANS: usize = 50_000;
/// The most edges a target may have, and so the most one face's span reads.
const MAX_TARGET_EDGES: usize = 200_000;

/// Bounds on the size of a segment's derivatives 1 to 4 in its own parameter over [0, 1]: a
/// line's and an arc's exactly, a polynomial Bézier's from its derivatives' control points (a
/// Bézier lies in their hull), a conic's from its rational form (`C d = N` differentiated by
/// Leibniz's rule, `d` at least its least value on [0, 1]). `None` for a shape that does not
/// bound (a conic weight that is not positive).
fn derivative_bounds(seg: &Seg2) -> Option<[f64; 4]> {
    let b = match *seg {
        Seg2::Line { a, b } => [b.dist(a), 0.0, 0.0, 0.0],
        Seg2::Arc { radius, sweep, .. } => {
            let s = sweep.abs();
            [radius * s, radius * s * s, radius * s.det_powi(3), radius * s.det_powi(4)]
        }
        Seg2::Cubic { p0, p1, p2, p3 } => polynomial_bounds(&[p0, p1, p2, p3]),
        Seg2::Bezier { n, ref p } => polynomial_bounds(p.get(..=usize::from(n))?),
        Seg2::Conic { a, apex, b, w } => {
            if !w.is_finite() || w <= 0.0 {
                return None;
            }
            // About `a`: N = 2w(apex - a)t(1 - t) + (b - a)t², d = 1 + 2(w - 1)t(1 - t), whose
            // Bernstein coefficients are (0, w(apex - a), b - a) and (1, w, 1).
            let (q1, q2) = ((apex - a) * w, b - a);
            let b0 = (apex - a).len().max(q2.len());
            let n1 = (q1 * 2.0).len().max(((q2 - q1) * 2.0).len());
            let n2 = ((q2 - q1 * 2.0) * 2.0).len();
            let (d1, d2) = (2.0 * (w - 1.0).abs(), 4.0 * (w - 1.0).abs());
            let dmin = (0.5 * (1.0 + w)).min(1.0);
            let b1 = (n1 + d1 * b0) / dmin;
            let b2 = (n2 + 2.0 * d1 * b1 + d2 * b0) / dmin;
            let b3 = (3.0 * d1 * b2 + 3.0 * d2 * b1) / dmin;
            let b4 = (4.0 * d1 * b3 + 6.0 * d2 * b2) / dmin;
            [b1, b2, b3, b4]
        }
    };
    b.iter().all(|x| x.is_finite()).then_some(b)
}

/// [`derivative_bounds`] of a segment's first coordinate alone (in wall coordinates, the way
/// round the wall; the height runs straight and does not turn the wrap): those of its shadow on
/// that axis, its control points' first coordinates (a Bézier or conic's shadow is the Bézier
/// or conic of its controls' shadows); an arc's are its own.
fn across_bounds(seg: &Seg2) -> Option<[f64; 4]> {
    match seg {
        Seg2::Arc { .. } => derivative_bounds(seg),
        _ => derivative_bounds(&seg.map_controls(|p| Vec2::new(p.x, 0.0))),
    }
}

/// [`derivative_bounds`] of the polynomial Bézier with control points `p`.
fn polynomial_bounds(p: &[Vec2]) -> [f64; 4] {
    let mut out = [0.0; 4];
    let mut diffs: Vec<Vec2> = p.to_vec();
    let mut factor = 1.0;
    for slot in &mut out {
        let degree = diffs.len().saturating_sub(1);
        if degree == 0 {
            break;
        }
        factor *= degree as f64;
        diffs = diffs.windows(2).map(|w| w[1] - w[0]).collect();
        *slot = factor * diffs.iter().map(|d| d.len()).fold(0.0, f64::max);
    }
    out
}

/// How many even spans a cubic Hermite fit of the wrap of a segment needs to stay within `room`
/// of it, from the segment's [`derivative_bounds`] `b`, those of its first coordinate alone
/// `across` ([`across_bounds`]: only the way round the wall bends the wrap) and the wall radius `r`. The wrap is
/// `axis z + r (radial cos(s/r) + tangent sin(s/r))`; Faà di Bruno's formula bounds its fourth
/// derivative by `M = |z''''| + |s''''| + (4|s'||s'''| + 3|s''|²)/r + 6|s'|²|s''|/r² + |s'|⁴/r³`,
/// and a Hermite cubic on a span of length h misses a function by at most `h⁴/384` of its
/// fourth derivative, in each of the three coordinates. `None` past [`MAX_SPANS`] or without room.
fn fit_spans(b: [f64; 4], across: [f64; 4], r: f64, room: f64) -> Option<usize> {
    let [s1, s2, s3, _] = across;
    if room.is_nan() || room <= 0.0 || r.is_nan() || r <= 0.0 {
        return None;
    }
    let m = 2.0 * b[3] + (4.0 * s1 * s3 + 3.0 * s2 * s2) / r + 6.0 * s1 * s1 * s2 / (r * r) + s1.det_powi(4) / r.det_powi(3);
    let n = (3f64.sqrt() * m / (384.0 * room)).det_powf(0.25).ceil().max(1.0);
    (n.is_finite() && n <= MAX_SPANS as f64).then_some(n as usize)
}

/// `seg` (sketch coordinates) in the wall's coordinates (arc length round the wall from the
/// sketch's radial, height along the axis): the sketch plane is tangent to the wall, so the map
/// is a rigid motion of the plane, which keeps every kind of segment (an arc turns, or runs the
/// other way round where the map mirrors). `None` for an arc where the frame is not tangent.
fn on_wall(seg: &Seg2, plane: &Plane, s0: f64, z0: f64, tangent: Vec3, axis: Vec3) -> Option<Seg2> {
    let m = |p: Vec2| Vec2::new(plane.dir_to_world(p).dot(tangent), plane.dir_to_world(p).dot(axis));
    let map = |p: Vec2| m(p) + Vec2::new(s0, z0);
    Some(match *seg {
        Seg2::Arc { center, radius, start, sweep } => {
            let (cx, cy) = (m(Vec2::new(1.0, 0.0)), m(Vec2::new(0.0, 1.0)));
            if (cx.len() - 1.0).abs() > 1e-9 || (cy.len() - 1.0).abs() > 1e-9 || cx.dot(cy).abs() > 1e-9 {
                return None;
            }
            let det = cx.x * cy.y - cx.y * cy.x;
            let dir = m(Vec2::new(start.det_cos(), start.det_sin()));
            Seg2::Arc { center: map(center), radius, start: dir.y.det_atan2(dir.x), sweep: sweep * det.signum() }
        }
        _ => seg.map_controls(map),
    })
}

/// A box round a segment: a line's ends, a polynomial or conic Bézier's control points (it lies
/// in their hull; a conic's weight is positive), an arc's ends and the extremes it sweeps over.
fn seg_box(seg: &Seg2) -> (Vec2, Vec2) {
    let points: Vec<Vec2> = match *seg {
        Seg2::Line { a, b } => vec![a, b],
        Seg2::Cubic { p0, p1, p2, p3 } => vec![p0, p1, p2, p3],
        Seg2::Conic { a, apex, b, .. } => vec![a, apex, b],
        Seg2::Bezier { n, ref p } => p.iter().take(usize::from(n) + 1).copied().collect(),
        Seg2::Arc { center, radius, start, sweep } => {
            let mut v = vec![seg.start(), seg.end()];
            let (lo, hi) = if sweep >= 0.0 { (start, start + sweep) } else { (start + sweep, start) };
            let quarter = std::f64::consts::FRAC_PI_2;
            let mut k = (lo / quarter).ceil();
            while k * quarter <= hi && v.len() < 8 {
                v.push(center + Vec2::from_angle(k * quarter) * radius);
                k += 1.0;
            }
            v
        }
    };
    let first = points.first().copied().unwrap_or_default();
    points.iter().fold((first, first), |(l, h), p| (Vec2::new(l.x.min(p.x), l.y.min(p.y)), Vec2::new(h.x.max(p.x), h.y.max(p.y))))
}

/// Whether segments `s` and `t` cross or come within `tol`: their boxes ([`seg_box`]) are
/// halved (exactly, [`Seg2Geom::split_half`]) until they part, or both are under `tol` across
/// where they meet. Out of `budget` halvings it answers that they meet, which refuses the
/// profile rather than build a body that crosses itself.
fn segs_meet(s: Seg2, t: Seg2, tol: f64, budget: &mut usize) -> bool {
    #[cfg(test)]
    scan::count::bump(|c| c.segs_meet += 1);
    let ((sl, sh), (tl, th)) = (seg_box(&s), seg_box(&t));
    if sl.x > th.x + tol || tl.x > sh.x + tol || sl.y > th.y + tol || tl.y > sh.y + tol {
        return false;
    }
    let (ss, ts) = ((sh - sl).len(), (th - tl).len());
    if ss <= tol && ts <= tol {
        return true;
    }
    if *budget == 0 {
        return true;
    }
    *budget -= 1;
    if ss >= ts {
        let (a, b) = s.split_half();
        segs_meet(a, t, tol, budget) || segs_meet(b, t, tol, budget)
    } else {
        let (a, b) = t.split_half();
        segs_meet(s, a, tol, budget) || segs_meet(s, b, tol, budget)
    }
}

/// Whether segment `s` lies strictly inside the box from `lo` to `hi`: its [`seg_box`] does, or
/// each half does (halved exactly, as in [`segs_meet`]), so control points past a limit that the
/// curve itself stays short of do not refuse it. A piece under `tol` across that still reaches a
/// limit, or running out of `budget` halvings, answers no, which refuses the profile.
fn clear_within(s: Seg2, lo: Vec2, hi: Vec2, tol: f64, budget: &mut usize) -> bool {
    let (sl, sh) = seg_box(&s);
    if sl.x > lo.x && sh.x < hi.x && sl.y > lo.y && sh.y < hi.y {
        return true;
    }
    if sh.x <= lo.x || sl.x >= hi.x || sh.y <= lo.y || sl.y >= hi.y || (sh - sl).len() <= tol || *budget == 0 {
        return false;
    }
    *budget -= 1;
    let (a, b) = s.split_half();
    clear_within(a, lo, hi, tol, budget) && clear_within(b, lo, hi, tol, budget)
}

/// A loop of one closed segment split into its two halves (both over the segment); any other
/// loop as it is.
fn split_single(l: &NumberedLoop) -> NumberedLoop {
    match (l.lp.segs.as_slice(), l.from.as_slice()) {
        ([seg], [from]) => {
            let (a, b) = seg.split_half();
            NumberedLoop { lp: Loop2 { segs: vec![a, b] }, from: vec![from.clone(), from.clone()] }
        }
        _ => l.clone(),
    }
}

/// The unit normal of a planar ring of points, along its turning (right-hand rule). The sum runs
/// about the ring's first point, not the origin: far from the origin, products of whole
/// coordinates would round away a small wall's area and tilt its normal.
fn newell(ring: &[Vec3]) -> Option<Vec3> {
    let n = ring.len();
    let o = *ring.first()?;
    let mut s = Vec3::ZERO;
    for i in 0..n {
        let (a, b) = (*ring.get(i)?, *ring.get((i + 1) % n)?);
        s += (a - o).cross(b - o);
    }
    s.normalized()
}

/// Face `face`'s distinct edges, each past the `max_edges`th an error when it is reached.
fn face_edges(body: &Body, face: usize, max_edges: usize) -> impl Iterator<Item = Result<u32>> {
    let mut edges: Vec<u32> = body.topology().face_edge_loops(face).unwrap_or_default().into_iter().flatten().map(|(e, _)| e).collect();
    edges.sort_unstable();
    edges.dedup();
    edges
        .into_iter()
        .enumerate()
        .map(move |(read, e)| if read < max_edges { Ok(e) } else { Err(fail("target boundary work limit or nonfinite geometry")) })
}

/// The span along `axis` from `o` of face `face`'s edges, from their exact bounds (a line's
/// ends, a circle's extreme heights, a spline's control points); `None` for any other curve.
/// A face with more edges than a target may have is refused.
fn face_axial_bounds(body: &Body, face: usize, o: Vec3, axis: Vec3) -> Result<Option<(f64, f64)>> {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let mut add = |z0: f64, z1: f64| -> Result<()> {
        if !z0.is_finite() || !z1.is_finite() {
            return Err(fail("target boundary work limit or nonfinite geometry"));
        }
        lo = lo.min(z0);
        hi = hi.max(z1);
        Ok(())
    };
    let height = |p: Vec3| (p - o).dot(axis);
    for e in face_edges(body, face, MAX_TARGET_EDGES) {
        let e = e?;
        let edge = body.edge_exact(e as usize).ok_or_else(|| fail("edge"))?;
        match &edge.curve {
            Curve::Line { .. } => {
                for t in edge.interval {
                    let z = height(curve_point(edge.parameters(), t).map_err(|e| fail(&e.0))?.ok_or_else(|| fail("edge point"))?);
                    add(z, z)?;
                }
            }
            Curve::Circle { frame, radius } => {
                let (x, y) = (Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
                let z = height(Vec3::from(frame.origin));
                let reach = radius * x.dot(axis).det_hypot(y.dot(axis));
                add(z - reach, z + reach)?;
            }
            Curve::Spline { points, .. } => {
                for p in points {
                    let z = height(Vec3::from(*p));
                    add(z, z)?;
                }
            }
            Curve::RationalSpline { homogeneous, .. } => {
                for h in homogeneous {
                    if !h[3].is_finite() || h[3] <= 0.0 {
                        return Ok(None);
                    }
                    let z = height(Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]));
                    add(z, z)?;
                }
            }
            Curve::Ellipse { frame, radii } => {
                // Height z + a cos t + b sin t over the edge's parameters: the cosine of
                // `wave_bounds` at unit radius.
                let (x, y) = (Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
                let (a, b) = (radii[0] * x.dot(axis), radii[1] * y.dot(axis));
                let z = height(Vec3::from(frame.origin));
                let Some([u0, u1]) = solidcraft_kernel::curves::curve_interval(&edge.curve, edge.form.as_ref(), edge.interval) else {
                    return Ok(None);
                };
                let [_, _, zl, zh] = wall::wave_bounds(u0, u1, 1.0, z, a, b);
                add(zl, zh)?;
            }
            Curve::Polyline { .. } | Curve::SurfaceIntersection { .. } => return Ok(None),
        }
    }
    Ok((lo.is_finite() && hi.is_finite()).then_some((lo, hi)))
}

fn profile_interval_overlaps(plane: &Plane, regions: &[Region2], o: Vec3, axis: Vec3, lo: f64, hi: f64) -> Result<bool> {
    let z0 = (plane.origin - o).dot(axis);
    let direction = Vec2::new(plane.x.dot(axis), plane.y.dot(axis));
    let mut count = 0usize;
    let mut overlaps = false;
    for region in regions {
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        for segment in &region.outer.segs {
            count = count.saturating_add(1);
            if count > 4096 {
                return Err(fail("profile geometry budget"));
            }
            let mut add = |p: Vec2| -> Result<()> {
                if !p.is_finite() || p.len() > 1e7 {
                    return Err(fail("nonfinite or excessive profile coordinates"));
                }
                let z = z0 + p.dot(direction);
                min = min.min(z);
                max = max.max(z);
                Ok(())
            };
            match *segment {
                Seg2::Line { a, b } => {
                    add(a)?;
                    add(b)?;
                }
                Seg2::Arc { center, radius, .. } => {
                    add(center)?;
                    if !radius.is_finite() || radius <= 0.0 || radius > 1e7 {
                        return Err(fail("invalid profile radius"));
                    }
                    let z = z0 + center.dot(direction);
                    min = min.min(z - radius * direction.len());
                    max = max.max(z + radius * direction.len());
                }
                Seg2::Cubic { p0, p1, p2, p3 } => {
                    for p in [p0, p1, p2, p3] {
                        add(p)?;
                    }
                }
                Seg2::Conic { a, apex, b, w } if w.is_finite() && w > 0.0 => {
                    for p in [a, apex, b] {
                        add(p)?;
                    }
                }
                Seg2::Bezier { n, p } if (1..=cad_values::MAX_BEZIER_DEGREE as u8).contains(&n) => {
                    for p in p.iter().take(usize::from(n) + 1) {
                        add(*p)?;
                    }
                }
                _ => return Err(fail("unsupported profile geometry")),
            }
        }
        overlaps |= min < hi && max > lo;
    }
    Ok(overlaps)
}

/// Profiles that share an edge made one: where one region's segment runs back over another's (the
/// same line or arc the other way, or a line along part of another's), the shared pieces are
/// dropped and what is left chained into outlines and holes. Regions that share nothing are
/// returned as they are. Every piece keeps the profile segments it ran over.
fn join_touching(regions: Vec<NumberedRegion>, tol: f64) -> Result<(Vec<NumberedRegion>, bool)> {
    use solidcraft_math::numbered::NumberedLoop as NL;
    let mut pieces: Vec<(Seg2, Vec<usize>)> = Vec::new();
    for lp in regions.iter().flat_map(NumberedRegion::loops) {
        pieces.extend(lp.lp.segs.iter().copied().zip(lp.from.iter().cloned()));
    }
    if pieces.len() > 8192 {
        return Ok((regions, false));
    }
    // A line is cut where another line along it starts or ends.
    let ends: Vec<Vec2> = pieces.iter().filter(|(s, _)| matches!(s, Seg2::Line { .. })).flat_map(|(s, _)| [s.start(), s.end()]).collect();
    let finder = scan::Ends::new(&ends, tol);
    let (mut near, mut picked): (Vec<usize>, Vec<Vec2>) = (Vec::new(), Vec::new());
    let mut cut: Vec<(Seg2, Vec<usize>)> = Vec::with_capacity(pieces.len());
    for (seg, from) in &pieces {
        let Seg2::Line { a, b } = *seg else {
            cut.push((*seg, from.clone()));
            continue;
        };
        let d = b - a;
        let ts = finder.along(a, b, tol, &mut near, &mut picked);
        let mut last = a;
        for t in ts.into_iter().chain(std::iter::once(1.0)) {
            let next = if t >= 1.0 { b } else { a + d * t };
            cut.push((Seg2::Line { a: last, b: next }, from.clone()));
            last = next;
        }
    }
    let same = |s: &Seg2, t: &Seg2| match (s, t) {
        (Seg2::Line { .. }, Seg2::Line { .. }) => s.start().dist(t.end()) <= tol && s.end().dist(t.start()) <= tol,
        // Two arcs of one circle between the same two points are one arc run back only when they
        // go round the same side: the two halves of a circle that a line cuts also end on each
        // other's ends, and dropping both would leave no outline.
        (Seg2::Arc { center: c, radius: r, .. }, Seg2::Arc { center: c2, radius: r2, .. }) => {
            c.dist(*c2) <= tol
                && (r - r2).abs() <= tol
                && s.start().dist(t.end()) <= tol
                && s.end().dist(t.start()) <= tol
                && s.mid().dist(t.mid()) <= tol
        }
        _ => match (curve_controls(s), curve_controls(t)) {
            // A spline run back over itself: its control points the other way round.
            (Some((p, w)), Some((q, w2))) => {
                p.len() == q.len() && (w - w2).abs() <= 1e-9 && p.iter().zip(q.iter().rev()).all(|(a, b)| a.dist(*b) <= tol)
            }
            _ => false,
        },
    };
    let gone = scan::cancel_pairs(&cut, tol, &same);
    if !gone.iter().any(|g| *g) {
        return Ok((regions, false));
    }
    let rest: Vec<(Seg2, Vec<usize>)> = cut.into_iter().zip(gone).filter_map(|(p, g)| (!g).then_some(p)).collect();
    let mut used = vec![false; rest.len()];
    let starts = scan::Starts::new(rest.iter().map(|(s, _)| s.start()).collect(), tol);
    let mut loops: Vec<NL> = Vec::new();
    for k in 0..rest.len() {
        if used[k] {
            continue;
        }
        used[k] = true;
        let Some((seg, from)) = rest.get(k) else { continue };
        let (start, mut end) = (seg.start(), seg.end());
        let mut lp = NL { lp: Loop2 { segs: vec![*seg] }, from: vec![from.clone()] };
        while end.dist(start) > tol {
            let next = starts.first_near(end, tol, &used, &mut near);
            let Some(j) = next else { return Err(fail("touching profiles do not close into outlines")) };
            used[j] = true;
            let Some((s, f)) = rest.get(j) else { continue };
            end = s.end();
            lp.lp.segs.push(*s);
            lp.from.push(f.clone());
            if lp.lp.segs.len() > 8192 {
                return Err(fail("touching profiles are too detailed"));
            }
        }
        loops.push(lp.merged_lines(solidcraft_math::numbered::continues_straight));
    }
    let (outers, holes): (Vec<NL>, Vec<NL>) = loops.into_iter().partition(|l| l.lp.signed_area() > 0.0);
    let mut joined: Vec<NumberedRegion> = outers.into_iter().map(|outer| NumberedRegion { outer, holes: Vec::new() }).collect();
    let outer_set = {
        let outers: Vec<&Loop2> = joined.iter().map(|r| &r.outer.lp).collect();
        scan::LoopSet::new(&outers, tol)
    };
    for hole in holes {
        let probe = hole.lp.segs.first().map(|s| s.start()).ok_or_else(|| fail("empty hole"))?;
        outer_set.holding(probe, &mut near);
        let area = |k: usize| joined.get(k).map_or(0.0, |r| r.outer.lp.signed_area());
        let owner = near
            .iter()
            .copied()
            .filter(|&k| joined.get(k).is_some_and(|r| scan::loop_contains(&r.outer.lp, probe)))
            .min_by(|&a, &b| area(a).total_cmp(&area(b)))
            .ok_or_else(|| fail("a hole of touching profiles lies outside them"))?;
        if let Some(region) = joined.get_mut(owner) {
            region.holes.push(hole);
        }
    }
    Ok((joined, true))
}

/// The control points of a spline piece (a cubic, a conic or a higher Bezier) and the conic's
/// weight (1 for the others); `None` for a line or an arc.
fn curve_controls(s: &Seg2) -> Option<(Vec<Vec2>, f64)> {
    match *s {
        Seg2::Cubic { p0, p1, p2, p3 } => Some((vec![p0, p1, p2, p3], 1.0)),
        Seg2::Conic { a, apex, b, w } => Some((vec![a, apex, b], w)),
        Seg2::Bezier { n, p } => Some((p.iter().take(usize::from(n) + 1).copied().collect(), 1.0)),
        _ => None,
    }
}

/// Whether edges `a` and `b` (a loop's number, the edge's place in it and the segment) cross or
/// come within `tol` of each other; two that meet end to end in a loop do not count.
fn edge_pair_hit(loops: &[&Loop2], a: &(usize, usize, Seg2), b: &(usize, usize, Seg2), tol: f64) -> bool {
    let ((l, i, s), (ll, j, t)) = (a, b);
    let len = loops.get(*l).map(|lp| lp.segs.len()).unwrap_or(0);
    if l == ll && ((*i + 1) % len == *j || (*j + 1) % len == *i) {
        return false;
    }
    #[cfg(test)]
    scan::count::bump(|c| c.edge_pairs += 1);
    let (a, b, c, d) = (s.start(), s.end(), t.start(), t.end());
    let ab = b - a;
    let cd = d - c;
    let cross = ab.cross(cd);
    let intersects = match (s, t) {
        (Seg2::Line { .. }, Seg2::Line { .. }) if cross.abs() > tol * tol => {
            let u = (c - a).cross(cd) / cross;
            let v = (c - a).cross(ab) / cross;
            (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v)
        }
        (Seg2::Line { .. }, Seg2::Line { .. }) => false,
        // A curve's chord is not the curve: halve both until their boxes part or meet.
        _ => {
            #[cfg(test)]
            scan::count::bump(|c| c.meet_entries += 1);
            let mut budget = 20_000usize;
            segs_meet(*s, *t, tol, &mut budget)
        }
    };
    intersects
        || [a, b].iter().any(|p| t.point_at(t.closest_param(*p)).dist(*p) < tol)
        || [c, d].iter().any(|p| s.point_at(s.closest_param(*p)).dist(*p) < tol)
}

fn validate_profiles(regions: &[Region2], tol: f64) -> Result<()> {
    let loops: Vec<_> = regions.iter().flat_map(|r| std::iter::once(&r.outer).chain(&r.holes)).collect();
    let edges: Vec<_> = loops.iter().enumerate().flat_map(|(l, lp)| lp.segs.iter().enumerate().map(move |(i, s)| (l, i, *s))).collect();
    // Only the pairs of edges that can come near each other are worked out ([`scan::any_edge_pair`]).
    let segs: Vec<Seg2> = edges.iter().map(|(_, _, s)| *s).collect();
    let touch = scan::any_edge_pair(&segs, tol, |k, m| match (edges.get(k), edges.get(m)) {
        (Some(a), Some(b)) => edge_pair_hit(&loops, a, b, tol),
        _ => false,
    });
    if touch {
        return Err(fail("profile boundaries intersect or touch"));
    }
    let outers: Vec<&Loop2> = regions.iter().map(|r| &r.outer).collect();
    let region_set = scan::LoopSet::new(&outers, tol);
    let mut near: Vec<usize> = Vec::new();
    for (i, r) in regions.iter().enumerate() {
        if r.area() <= tol * tol {
            return Err(fail("profile has no area"));
        }
        let holes: Vec<&Loop2> = r.holes.iter().collect();
        let hole_set = scan::LoopSet::new(&holes, tol);
        for (h, lp) in r.holes.iter().enumerate() {
            if !scan::loop_contains(&r.outer, lp.segs.first().ok_or_else(|| fail("empty hole"))?.start()) {
                return Err(fail("hole outside profile"));
            }
            hole_set.after(h, &mut near);
            for &o in &near {
                let Some(other) = r.holes.get(o) else { continue };
                if scan::loop_contains(lp, other.segs.first().ok_or_else(|| fail("empty hole"))?.start())
                    || scan::loop_contains(other, lp.segs.first().ok_or_else(|| fail("empty hole"))?.start())
                {
                    return Err(fail("nested profile holes"));
                }
            }
        }
        region_set.after(i, &mut near);
        for &o in &near {
            let Some(other) = regions.get(o) else { continue };
            if scan::region_contains(r, other.outer.segs.first().ok_or_else(|| fail("empty profile"))?.start())
                || scan::region_contains(other, r.outer.segs.first().ok_or_else(|| fail("empty profile"))?.start())
            {
                return Err(fail("overlapping profiles"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_geom::prelude::*;
    use solidcraft_kernel::offset::surf_of;

    /// The short prism's cut that fails is asked the other way; its answer is kept, and a stopped
    /// one is passed on without asking again.
    #[test]
    fn a_failed_quick_answer_is_asked_the_other_way_and_a_stopped_one_passed_on() {
        let failed = || KernelError::Failed("the cut failed".into());
        assert!(!answer_or(Ok(Some(false)), || Err(failed())).unwrap());
        assert!(answer_or(Ok(None), || Ok(true)).unwrap());
        assert!(answer_or(Err(failed()), || Ok(true)).unwrap());
        assert!(matches!(answer_or::<bool>(Err(failed()), || Err(KernelError::Invalid("no".into()))), Err(KernelError::Invalid(_))));
        let mut asked = false;
        let stopped = answer_or(Err(KernelError::Stopped("cancelled".into())), || {
            asked = true;
            Ok(true)
        });
        assert!(matches!(stopped, Err(KernelError::Stopped(_))) && !asked);
    }

    fn profile() -> Region2 {
        Region2 { outer: Loop2::polygon(&[Vec2::new(-2., 5.), Vec2::new(2., 5.), Vec2::new(2., 10.), Vec2::new(-2., 10.)]), holes: vec![] }
    }
    fn plane() -> Plane {
        Plane::new(Vec3::Y * 10., -Vec3::X, Vec3::Z).unwrap()
    }
    fn volume(b: &Body) -> f64 {
        solidcraft_kernel::measure(b).unwrap().volume
    }
    /// A slab with one end round: a half cylinder of radius 10 about z, from y = 10 round by
    /// x = -10 to y = -10, carried on by the planes y = ±10 out to x = `length`, 20 tall.
    pub(super) fn round_ended(length: f64) -> solidcraft_kernel::Body {
        let half = std::f64::consts::FRAC_PI_2;
        let outline = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(0., -10.), b: Vec2::new(length, -10.) },
                Seg2::Line { a: Vec2::new(length, -10.), b: Vec2::new(length, 10.) },
                Seg2::Line { a: Vec2::new(length, 10.), b: Vec2::new(0., 10.) },
                Seg2::Arc { center: Vec2::ZERO, radius: 10., start: half, sweep: std::f64::consts::PI },
            ],
        };
        solidcraft_kernel::extrude(&Plane::XY, &[Region2 { outer: outline, holes: vec![] }], 0., 20.).unwrap().remove(0)
    }

    /// A sketch tangent to [`round_ended`]'s wall at x = -10, its x running towards -y.
    fn on_round_end() -> Plane {
        Plane::new(Vec3::new(-10., 0., 10.), -Vec3::Y, Vec3::Z).unwrap()
    }
    /// Two profiles on either side of one cubic or conic edge are one profile: the edge goes, not
    /// left as a two-piece sliver loop that the extrude refuses.
    #[test]
    fn touching_profiles_that_share_a_spline_edge_join_without_a_sliver() {
        let (o, e) = (Vec2::new(0., 0.), Vec2::new(4., 0.));
        let curves =
            [Seg2::Cubic { p0: o, p1: Vec2::new(1., 2.), p2: Vec2::new(3., 2.), p3: e }, Seg2::Conic { a: o, apex: Vec2::new(2., 3.), b: e, w: 0.7 }];
        for curve in curves {
            let back = match curve {
                Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic { p0: p3, p1: p2, p2: p1, p3: p0 },
                Seg2::Conic { a, apex, b, w } => Seg2::Conic { a: b, apex, b: a, w },
                other => other,
            };
            let below = Region2 { outer: Loop2 { segs: vec![curve, Seg2::Line { a: e, b: o }] }, holes: vec![] };
            let above = Region2 {
                outer: Loop2 {
                    segs: vec![
                        Seg2::Line { a: o, b: Vec2::new(0., 5.) },
                        Seg2::Line { a: Vec2::new(0., 5.), b: Vec2::new(4., 5.) },
                        Seg2::Line { a: Vec2::new(4., 5.), b: e },
                        back,
                    ],
                },
                holes: vec![],
            };
            let numbered: Vec<NumberedRegion> =
                solidcraft_math::numbered::number_regions(&[below, above]).iter().map(NumberedRegion::oriented).collect();
            let (joined, touched) = join_touching(numbered, 1e-7).unwrap();
            assert!(touched, "{curve:?}");
            assert_eq!(joined.len(), 1, "{curve:?}");
            let region = &joined[0];
            assert!(region.holes.is_empty() && region.outer.lp.segs.len() == 4, "{curve:?}: {:?}", region.outer.lp.segs);
            assert!((region.outer.lp.signed_area() - 20.0).abs() < 1e-9, "{curve:?}");
        }
    }
    /// A circle of radius 3 that a line cuts in two is two profiles, each an arc and the line.
    /// The two arcs run between the same two points, one round each side, so they are not one
    /// arc run back: joined, the profiles are the whole disc, area 9π. A deboss or an emboss of
    /// both halves 0.2 deep changes the volume by 9π × 0.2, as a cut of the disc does.
    #[test]
    fn the_halves_of_a_circle_a_line_cuts_join_into_the_disc() {
        use std::f64::consts::PI;
        let r: f64 = 3.;
        let disc = 9. * PI;
        let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(40., 40., 20.)).unwrap();
        let top_face = face_where(&block, |s| matches!(s, Surf::Plane { n, .. } if n.z > 0.5));
        let at = emboss_anchor(&block, top_face, Vec3::new(20., 20., 20.)).unwrap();
        let sketch = Plane::new(Vec3::new(20., 20., 20.), Vec3::X, Vec3::Y).unwrap();
        let v = volume(&block);
        // Through the centre (two half circles) and off it, along x = 1 (a short and a long arc).
        for x in [0., 1.] {
            let h = (r * r - x * x).sqrt();
            let (top, bottom) = (Vec2::new(x, h), Vec2::new(x, -h));
            let a = (x / r).det_acos();
            let arc = |start: f64, sweep: f64| Seg2::Arc { center: Vec2::ZERO, radius: r, start, sweep };
            let left = Region2 { outer: Loop2 { segs: vec![arc(a, 2. * (PI - a)), Seg2::Line { a: bottom, b: top }] }, holes: vec![] };
            let right = Region2 { outer: Loop2 { segs: vec![arc(-a, 2. * a), Seg2::Line { a: top, b: bottom }] }, holes: vec![] };
            let halves = [left, right];
            let numbered: Vec<NumberedRegion> = solidcraft_math::numbered::number_regions(&halves).iter().map(NumberedRegion::oriented).collect();
            let (joined, touched) = join_touching(numbered, 1e-7).unwrap();
            assert!(touched, "x = {x}");
            assert_eq!(joined.len(), 1, "x = {x}");
            let region = &joined[0];
            assert!(region.holes.is_empty() && region.outer.lp.segs.len() == 2, "x = {x}: {:?}", region.outer.lp.segs);
            assert!((region.outer.lp.signed_area() - disc).abs() < 1e-9, "x = {x}: {}", region.outer.lp.signed_area());
            for depth in [0.2, -0.2] {
                let result = emboss_project_face(&block, top_face, at, &sketch, &halves, depth).unwrap();
                assert_eq!(result.shell_count(), 1);
                let change = volume(&result) - v;
                assert!((change - disc * depth).abs() < 1e-6, "x = {x}, depth {depth}: {change} vs {}", disc * depth);
            }
        }
    }
    #[test]
    fn a_wrap_carries_on_onto_a_tangent_plane() {
        let body = round_ended(15.);
        let before = volume(&body);
        let (r, quarter) = (10., 5. * std::f64::consts::PI);
        // A rectangle from 12 to 20 along the wall, across the seam at 5π, 6 tall: its part on the
        // wall is a slice of a ring, its part on the plane a box.
        let rect =
            Region2 { outer: Loop2::polygon(&[Vec2::new(12., -3.), Vec2::new(20., -3.), Vec2::new(20., 3.), Vec2::new(12., 3.)]), holes: vec![] };
        for (depth, mirror) in [(0.5, 1.), (-0.5, 1.), (0.5, -1.), (-0.5, -1.)] {
            let region = Region2 {
                outer: Loop2 { segs: rect.outer.segs.iter().map(|s| s.map_controls(|p| Vec2::new(p.x * mirror, p.y))).collect() },
                holes: vec![],
            };
            let rr: f64 = r + depth;
            let result = emboss_cylinder(&body, &on_round_end(), std::slice::from_ref(&region), depth).unwrap();
            assert_eq!(result.shell_count(), 1);
            assert!(result.validity().is_empty());
            let (on_wall, on_plane) = ((quarter - 12.) * 6., (20. - quarter) * 6.);
            let want = depth.signum() * on_wall * (rr * rr - r * r).abs() / (2. * r) + depth * on_plane;
            let change = volume(&result) - before;
            assert!((change - want).abs() < 1e-6, "depth {depth} mirror {mirror}: {change} vs {want}");
        }
        // A profile whose first edge lies wholly on the plane: the inferred pick is still on the
        // wall face, and replaying it builds the emboss.
        let wedge = Region2 { outer: Loop2::polygon(&[Vec2::new(14., 0.), Vec2::new(22., -3.), Vec2::new(22., 3.)]), holes: vec![] };
        let (_, at) = infer_cylinder_emboss(&body, &on_round_end(), std::slice::from_ref(&wedge), 0.5).unwrap().unwrap();
        assert!(at.x < 1e-9, "the pick {at:?} is on the round end");
        let replayed = emboss_cylinder_at(&body, at, &on_round_end(), std::slice::from_ref(&wedge), 0.5);
        assert!(replayed.is_ok(), "{:?}", replayed.map(|_| ()));
    }

    /// #21420: a sketch on the plane beside a round touches the round along the seam itself. Profiles
    /// that run across the seam are carried round the wall, as from a sketch that touches it inside.
    #[test]
    fn profiles_drawn_on_the_tangent_plane_run_on_round_the_wall() {
        let body = round_ended(15.);
        let before = volume(&body);
        let box_of = |a: f64, b: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(a, -3.), Vec2::new(b, -3.), Vec2::new(b, 3.), Vec2::new(a, 3.)]),
            holes: vec![],
        };
        // The wall is seen from either of its ends: past the seam it runs on along the sketch's x
        // from y = 10, against it from y = -10.
        let sketches = [
            (Plane::new(Vec3::new(0., 10., 10.), -Vec3::X, Vec3::Z).unwrap(), 1.),
            (Plane::new(Vec3::new(0., -10., 10.), Vec3::X, Vec3::Z).unwrap(), -1.),
        ];
        for (sketch, way) in sketches {
            let along = |a: f64, b: f64| if way > 0. { box_of(a, b) } else { box_of(-b, -a) };
            // 6 tall: one profile 8 long on the plane and 5 on the round, or two that leave the
            // seam clear between them, 6 on the plane and 4 on the round.
            for (regions, flat, round) in [(vec![along(-8., 5.)], 8., 5.), (vec![along(-7., -1.), along(1., 5.)], 6., 4.)] {
                let (_, at) = infer_cylinder_emboss(&body, &sketch, &regions, 0.5).unwrap().expect("the round is found");
                assert!(at.x < 0., "the pick {at:?} is on the round");
                let result = emboss_cylinder_at(&body, at, &sketch, &regions, 0.5).unwrap();
                assert_eq!(result.shell_count(), 1);
                assert!(result.validity().is_empty());
                let want = 6. * (flat * 0.5 + round * (10.5 * 10.5 - 100.) / 20.);
                let change = volume(&result) - before;
                assert!((change - want).abs() < 1e-6, "way {way}, {} profiles: {change} vs {want}", regions.len());
                // Sunk, they are still cut straight in from the plane.
                assert!(infer_cylinder_emboss(&body, &sketch, &regions, -0.5).unwrap().is_none(), "way {way}");
            }
            // On one side of the seam alone, or up to it, nothing runs round: built as before.
            for region in [along(-8., -1.), along(1., 5.), along(-8., 0.), along(0., 5.)] {
                assert!(infer_cylinder_emboss(&body, &sketch, &[region], 0.5).unwrap().is_none(), "way {way}");
            }
            // With no face picked, the round is taken where it can take the profile. One it cannot
            // take (past the wall's end, z = 20) is left to be raised flat, over the round.
            let tall = |a: f64, b: f64| {
                let mut region = along(a, b);
                region.outer = Loop2::polygon(&region.outer.segs.iter().map(|s| Vec2::new(s.start().x, s.start().y * 4.)).collect::<Vec<_>>());
                region
            };
            assert!(infer_unpicked_cylinder_emboss(&body, &sketch, &[along(-8., 5.)], 0.5).unwrap().is_some_and(|(_, _, on_edge)| on_edge));
            assert!(infer_cylinder_emboss(&body, &sketch, &[tall(-8., 5.)], 0.5).is_err(), "way {way}");
            assert!(infer_unpicked_cylinder_emboss(&body, &sketch, &[tall(-8., 5.)], 0.5).unwrap().is_none(), "way {way}");
            for (region, over) in
                [(along(-8., 5.), true), (tall(-8., 5.), true), (along(1., 5.), true), (along(-8., 0.), false), (along(-8., -1.), false)]
            {
                assert_eq!(stands_off_round(&body, &sketch, &[region]).unwrap(), over, "way {way}");
            }
        }
    }

    /// A block whose side is two tangent rounds: radius 10 about the origin from (-10, 0) by (0, -10)
    /// to (10, 0), then radius 20 about (-10, 0) on to (-10, 20), closed by the line x = -10; 10 tall.
    /// `first` is the piece of the outline it starts with, which the order of the faces follows.
    fn two_rounds(first: usize) -> Body {
        let pi = std::f64::consts::PI;
        let mut outline = Loop2 {
            segs: vec![
                Seg2::Arc { center: Vec2::ZERO, radius: 10., start: pi, sweep: pi },
                Seg2::Arc { center: Vec2::new(-10., 0.), radius: 20., start: 0., sweep: pi / 2. },
                Seg2::Line { a: Vec2::new(-10., 20.), b: Vec2::new(-10., 0.) },
            ],
        };
        outline.segs.rotate_left(first);
        solidcraft_kernel::extrude(&Plane::XY, &[Region2 { outer: outline, holes: vec![] }], 0., 10.).unwrap().remove(0)
    }

    /// A raised profile across the line where two rounds meet follows both, each about its own axis:
    /// from a sketch that touches one of them inside, and from one that touches both on that line.
    #[test]
    fn a_raised_wrap_carries_on_onto_a_second_round() {
        let body = two_rounds(0);
        let before = volume(&body);
        let c = 5. * std::f64::consts::PI;
        // What a profile's area on each round adds, 0.5 high: a slice of a ring.
        let added = |on_small: f64, on_big: f64| on_small * (10.5 * 10.5 - 100.) / 20. + on_big * (20.5 * 20.5 - 400.) / 40.;
        let rect = |x0: f64, x1: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(x0, -2.), Vec2::new(x1, -2.), Vec2::new(x1, 2.), Vec2::new(x0, 2.)]),
            holes: vec![],
        };
        let ring = |x: f64| Region2 { outer: Loop2::circle(Vec2::new(x, 0.), 3.), holes: vec![Loop2::circle(Vec2::new(x, 0.), 1.5).reversed()] };
        let half = std::f64::consts::PI * (9. - 2.25) / 2.;
        // Touching the small round at (0, -10), the line they share 5π along; touching the big one
        // at 45° from it, 5π back the other way; and touching both on that line, seen both ways up.
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let on_small = Plane::new(Vec3::new(0., -10., 5.), Vec3::X, Vec3::Z).unwrap();
        let on_big = Plane::new(Vec3::new(20. * h - 10., 20. * h, 5.), Vec3::new(-h, h, 0.), Vec3::Z).unwrap();
        let on_line = Plane::new(Vec3::new(10., 0., 5.), Vec3::Y, Vec3::Z).unwrap();
        let turned = Plane::new(Vec3::new(10., 0., 5.), -Vec3::Y, -Vec3::Z).unwrap();
        let cases = [
            ("small", on_small, rect(12., 19.), 4. * (c - 12.), 4. * (19. - c)),
            ("small ring", on_small, ring(c), half, half),
            ("big", on_big, rect(-c - 3., -c + 5.), 12., 20.),
            ("big ring", on_big, ring(-c), half, half),
            ("line", on_line, rect(-4., 3.), 16., 12.),
            ("line ring", on_line, ring(0.), half, half),
            ("line turned", turned, rect(-4., 3.), 12., 16.),
        ];
        for (name, sketch, region, on_small, on_big) in cases {
            // A circle's own seam lies off the line, not on it.
            let regions = [region];
            let (face, at) =
                infer_cylinder_emboss(&body, &sketch, &regions, 0.5).unwrap_or_else(|e| panic!("{name}: {e}")).expect("a round is found");
            assert!(matches!(face_surf(&body, face), Some(Surf::Cylinder { .. })), "{name}");
            assert!(infer_unpicked_cylinder_emboss(&body, &sketch, &regions, 0.5).unwrap().is_some(), "{name}");
            // From a pick on either round where the sketch touches both.
            let picks = if name.starts_with("line") { vec![at, Vec3::new(0., -10., 5.), Vec3::new(20. * h - 10., 20. * h, 5.)] } else { vec![at] };
            for at in picks {
                let result = emboss_cylinder_at(&body, at, &sketch, &regions, 0.5).unwrap_or_else(|e| panic!("{name} at {at:?}: {e}"));
                assert_eq!(result.shell_count(), 1, "{name}");
                assert!(result.validity().is_empty(), "{name}");
                let (change, want) = (volume(&result) - before, added(on_small, on_big));
                assert!((change - want).abs() < 1e-4, "{name} at {at:?}: {change} vs {want}");
            }
        }
        // Over the big round, the whole small one and onto the flat side past it, which only the small
        // round's wrap reaches: whichever round comes first in the body or was picked.
        for first in 0..3 {
            let body = two_rounds(first);
            let regions = [rect(-33., 4.)];
            let (_, at) = infer_unpicked_cylinder_emboss(&body, &on_line, &regions, 0.5).unwrap().map(|(f, at, _)| (f, at)).expect("a round");
            for at in [at, Vec3::new(0., -10., 5.), Vec3::new(20. * h - 10., 20. * h, 5.)] {
                let result = emboss_cylinder_at(&body, at, &on_line, &regions, 0.5).unwrap_or_else(|e| panic!("{first} at {at:?}: {e}"));
                assert_eq!(result.shell_count(), 1, "{first}");
                let (change, want) = (volume(&result) - before, added(8. * c, 16.) + 4. * (33. - 2. * c) * 0.5);
                assert!((change - want).abs() < 1e-4, "{first} at {at:?}: {change} vs {want}");
            }
        }
        // Past the big round's far edge, 10π on from the line, nothing carries it on.
        let e = emboss_cylinder(&body, &on_small, &[rect(12., 3. * c + 1.)], 0.5).map(|_| ()).unwrap_err().to_string();
        assert!(e.contains("runs past a side edge") && e.contains("faces tangent to it"), "{e}");
    }

    #[test]
    fn curves_and_holes_wrap_across_the_seam_onto_the_plane() {
        let body = round_ended(15.);
        let before = volume(&body);
        let r = 10.;
        let c = 5. * std::f64::consts::PI;
        // Each shape symmetric about a point on the seam (x = 5π, height 0 in the sketch): half of
        // it on the wall, half on the plane.
        let k = 0.552_284_749_830_793_4 * 2.;
        let at = |x: f64, y: f64| Vec2::new(c + x, y);
        // The blob turned 45°, so no corner of it lies on the seam.
        let turned = |x: f64, y: f64| {
            let h = std::f64::consts::FRAC_1_SQRT_2;
            at(h * (x - y), h * (x + y))
        };
        let blob = Loop2 {
            segs: vec![
                Seg2::Cubic { p0: turned(2., 0.), p1: turned(2., k), p2: turned(k, 2.), p3: turned(0., 2.) },
                Seg2::Cubic { p0: turned(0., 2.), p1: turned(-k, 2.), p2: turned(-2., k), p3: turned(-2., 0.) },
                Seg2::Cubic { p0: turned(-2., 0.), p1: turned(-2., -k), p2: turned(-k, -2.), p3: turned(0., -2.) },
                Seg2::Cubic { p0: turned(0., -2.), p1: turned(k, -2.), p2: turned(2., -k), p3: turned(2., 0.) },
            ],
        };
        let shapes = [
            Region2 { outer: Loop2::circle(Vec2::new(c, 0.), 2.), holes: vec![] },
            Region2 { outer: Loop2::circle(Vec2::new(c, 0.), 3.), holes: vec![Loop2::circle(Vec2::new(c, 0.), 1.5).reversed()] },
            Region2 { outer: Loop2::polygon(&[at(-3., -1.), at(1., -3.), at(3., 1.), at(-1., 3.)]), holes: vec![] },
            Region2 { outer: blob, holes: vec![] },
        ];
        for (i, region) in shapes.iter().enumerate() {
            for (depth, mirror) in [(0.5, 1.), (-0.5, -1.)] {
                let region = Region2 {
                    outer: Loop2 { segs: region.outer.segs.iter().map(|s| s.map_controls(|p| Vec2::new(p.x * mirror, p.y))).collect() },
                    holes: region
                        .holes
                        .iter()
                        .map(|h| Loop2 { segs: h.segs.iter().map(|s| s.map_controls(|p| Vec2::new(p.x * mirror, p.y))).collect() })
                        .collect(),
                };
                let region = Region2 { outer: region.outer.ccw(), holes: region.holes.iter().map(|h| h.ccw().reversed()).collect() };
                let rr: f64 = r + depth;
                let result = emboss_cylinder(&body, &on_round_end(), std::slice::from_ref(&region), depth);
                let result = result.unwrap_or_else(|e| panic!("shape {i} depth {depth}: {e}"));
                assert_eq!(result.shell_count(), 1);
                assert!(result.validity().is_empty(), "shape {i}");
                let half = region.area() / 2.;
                let want = depth.signum() * half * (rr * rr - r * r).abs() / (2. * r) + depth * half;
                let change = volume(&result) - before;
                assert!((change - want).abs() < 1e-5 * region.area(), "shape {i} depth {depth}: {change} vs {want}");
            }
        }
    }

    /// A cut that notches the tangent plane (#21423's case table): the wrap carries on onto the
    /// plane where its material is, as on a plane without the notch, and a profile reaching into
    /// the notch is refused.
    #[test]
    fn a_wrap_carries_on_onto_a_tangent_plane_a_cut_has_notched() {
        let seam = 5. * std::f64::consts::PI;
        let body = round_ended(15.);
        let notch = |x0: f64, z0: f64| {
            let tool = solidcraft_kernel::box_solid(Vec3::new(x0, -11., z0), Vec3::new(x0 + 2., -9., 21.)).unwrap();
            solidcraft_kernel::boolean(&body, &tool, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap()
        };
        // From 12 to 20 along the wall, heights 7 to 13: on the plane y = -10, x 0 to 20 - 5π.
        let rect =
            Region2 { outer: Loop2::polygon(&[Vec2::new(12., -3.), Vec2::new(20., -3.), Vec2::new(20., 3.), Vec2::new(12., 3.)]), holes: vec![] };
        // The notch at the plane's top edge, clear of the profile.
        let notched = notch(10., 17.);
        let before = volume(&notched);
        for depth in [0.5, -0.5] {
            let result = emboss_cylinder(&notched, &on_round_end(), std::slice::from_ref(&rect), depth).unwrap();
            assert_eq!(result.shell_count(), 1);
            assert!(result.validity().is_empty());
            let rr: f64 = 10. + depth;
            let want = depth.signum() * (seam - 12.) * 6. * (rr * rr - 100.).abs() / 20. + depth * (20. - seam) * 6.;
            let change = volume(&result) - before;
            assert!((change - want).abs() < 1e-6, "depth {depth}: {change} vs {want}");
        }
        // The notch down to height 12, over the profile's part on the plane.
        let e = emboss_cylinder(&notch(2., 12.), &on_round_end(), std::slice::from_ref(&rect), 0.5).map(|_| ()).unwrap_err();
        assert!(e.to_string().contains("an edge of a plane tangent"), "{e}");
    }

    /// #34336: past a side edge, a profile is told to get narrower once its width round the wall
    /// reaches the wall's less the two clearances, and to move otherwise. A curved side's width
    /// is its curve's own: the cubic (2,5), (14,5), (14,15), (2,15) turns at x = 11, so the
    /// profile is 9 wide, where a polyline within a thousandth reads about 8.99924 and would send
    /// a profile exactly as wide as a 9 wall to be moved, which cannot fit it.
    #[test]
    fn a_curved_profile_as_wide_as_the_wall_is_told_to_get_narrower() {
        let v = Vec2::new;
        let region = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Cubic { p0: v(2., 5.), p1: v(14., 5.), p2: v(14., 15.), p3: v(2., 15.) },
                    Seg2::Line { a: v(2., 15.), b: v(2., 5.) },
                ],
            },
            holes: vec![],
        };
        let tol = 1e-6;
        let e = past_side_edge(&region, 9., false, false, tol).to_string();
        assert!(e.contains("it is 9.00 mm wide round the wall, and the wall 9.00 mm; make the profile narrower"), "{e}");
        // A tenth of a micron wider than the profile and its clearances: it fits once moved.
        let e = past_side_edge(&region, 9. + 2. * tol + 1e-4, false, false, tol).to_string();
        assert!(e.contains("move the profile round onto the wall"), "{e}");
    }

    #[test]
    fn the_wrap_onto_a_plane_stops_at_its_end_and_takes_a_chamfered_edge() {
        let seam = 5. * std::f64::consts::PI;
        let rect = |x0: f64, x1: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(x0, -3.), Vec2::new(x1, -3.), Vec2::new(x1, 3.), Vec2::new(x0, 3.)]),
            holes: vec![],
        };
        // Past the plane's far end, 5 on from the seam.
        let short = round_ended(5.);
        let e = emboss_cylinder(&short, &on_round_end(), &[rect(12., seam + 6.)], 0.5).map(|_| ()).unwrap_err().to_string();
        // A side edge, not an endcap (#34336): the profile, 6 high about mid-height, is clear of both.
        assert!(e.contains("runs past a side edge") && e.contains("planes tangent to it") && e.contains("move the profile"), "{e}");
        // A corner on the seam itself.
        let e = emboss_cylinder(&short, &on_round_end(), &[rect(12., seam)], 0.5).map(|_| ()).unwrap_err();
        assert!(e.to_string().contains("touches the seam"), "{e}");
        // The bottom edges chamfered: the planes' lower edges are straight splines, and the wrap
        // still carries on across the seam.
        let body = round_ended(15.);
        let chamfered = solidcraft_kernel::chamfer(&body, &[Vec3::new(-10., 0., 0.), Vec3::new(7.5, 10., 0.), Vec3::new(7.5, -10., 0.)], 1.).unwrap();
        let before = volume(&chamfered);
        let result = emboss_cylinder(&chamfered, &on_round_end(), &[rect(12., 20.)], 0.5).unwrap();
        let rr: f64 = 10.5;
        let want = (seam - 12.) * 6. * (rr * rr - 100.) / 20. + (20. - seam) * 6. * 0.5;
        let change = volume(&result) - before;
        assert!((change - want).abs() < 1e-6, "{change} vs {want}");
        // A long plane: the footprint's middle lies turns round from the wall, and the wall's
        // slanted edge, fitted on the wall's form, still lands on the wall.
        // The wall a 120° sketch arc (its form two arcs of 60°, not on the quarter grid), with
        // planes 60 long tangent to it either side.
        let third = std::f64::consts::FRAC_PI_3;
        let at = |t: f64| Vec2::new(10. * t.det_cos(), 10. * t.det_sin());
        let (a0, a1) = (at(2. * third), at(4. * third));
        let (b0, b1) = (a0 + Vec2::new(0.866_025_403_784_438_6, 0.5) * 60., a1 + Vec2::new(0.866_025_403_784_438_6, -0.5) * 60.);
        let outline = Loop2 {
            segs: vec![
                Seg2::Arc { center: Vec2::ZERO, radius: 10., start: 2. * third, sweep: 2. * third },
                Seg2::Line { a: a1, b: b1 },
                Seg2::Line { a: b1, b: b0 },
                Seg2::Line { a: b0, b: a0 },
            ],
        };
        let long = solidcraft_kernel::extrude(&Plane::XY, &[Region2 { outer: outline, holes: vec![] }], 0., 20.).unwrap().remove(0);
        let before = volume(&long);
        let seam = 10. * third;
        let slanted =
            Region2 { outer: Loop2::polygon(&[Vec2::new(8., -3.), Vec2::new(66., -3.), Vec2::new(68., 3.), Vec2::new(10., 3.)]), holes: vec![] };
        let result = emboss_cylinder(&long, &on_round_end(), std::slice::from_ref(&slanted), 0.5).unwrap();
        assert!(result.validity().is_empty());
        let on_wall = 6. * (seam - 9.);
        let want = on_wall * (rr * rr - 100.) / 20. + (348. - on_wall) * 0.5;
        let change = volume(&result) - before;
        assert!((change - want).abs() < 1e-5 * 348., "{change} vs {want}");
    }
    #[test]
    fn inference_uses_finite_wall_footprint_and_an_interior_profile_anchor() {
        let near = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10., 20.).unwrap();
        let far = solidcraft_kernel::cylinder(Vec3::Z * 100., Vec3::Z, 10., 20.).unwrap();
        let other = solidcraft_kernel::cylinder(Vec3::Z * 120., Vec3::Z, 8., 10.).unwrap();
        let unsupported = solidcraft_kernel::ops::join_pieces(vec![far.clone(), other]).unwrap().unwrap();
        let regions = [profile()];
        for body in [&far, &unsupported] {
            assert!(infer_cylinder_emboss(body, &plane(), &regions, 1.).unwrap().is_none());
        }
        for x in [20., 80.] {
            let base = solidcraft_kernel::cylinder(Vec3::X * x, Vec3::Z, 10., 20.).unwrap();
            let step = solidcraft_kernel::cylinder(Vec3::X * x + Vec3::Z * 20., Vec3::Z, 8., 10.).unwrap();
            let remote = solidcraft_kernel::ops::join_pieces(vec![base, step]).unwrap().unwrap();
            let inferred = infer_cylinder_emboss(&remote, &plane(), &regions, 1.);
            if x == 20. {
                // The offset puts this footprint about two radians round the base wall, which is
                // one face over a whole turn: a wall of a stepped body wraps (#12029).
                assert!(inferred.unwrap().is_some());
            } else {
                assert!(inferred.unwrap().is_none());
            }
        }
        let (index, anchor) = infer_cylinder_emboss(&near, &plane(), &regions, 1.).unwrap().unwrap();
        assert!(anchor.z > 0. && anchor.z < 20.);
        assert!((anchor.x.det_hypot(anchor.y) - 10.).abs() < 1e-9);
        assert!(cylinder_emboss_anchor(&near, index, anchor).unwrap().dist(anchor) < 1e-10);
        let shifted = Plane::new(Vec3::new(-3., 10., 0.), -Vec3::X, Vec3::Z).unwrap();
        let shifted_profile =
            Region2 { outer: Loop2::polygon(&[Vec2::new(-5., 5.), Vec2::new(-1., 5.), Vec2::new(-1., 10.), Vec2::new(-5., 10.)]), holes: vec![] };
        let (_, other_anchor) = infer_cylinder_emboss(&near, &shifted, std::slice::from_ref(&shifted_profile), 1.).unwrap().unwrap();
        assert!(other_anchor.dist(anchor) < 1e-10);
        let before = near.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
        let result = emboss_cylinder_at(&near, other_anchor, &shifted, &[shifted_profile], 1.).unwrap();
        assert!((result.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume - before - 21.).abs() < 0.02);
        assert!(infer_cylinder_emboss(&near, &plane(), &regions, -10.).is_err());
        let inward = Plane::new(Vec3::Y * 10., Vec3::X, Vec3::Z).unwrap();
        assert!(infer_cylinder_emboss(&near, &inward, &regions, 1.).unwrap_err().to_string().contains("outwards"));
    }
    /// A sketch plane tangent to an outside wall and facing into the cylinder is refused with what
    /// is wrong and what to do, raised or sunk. A cylinder of radius 20 and height 40, a profile
    /// 8 round the wall and 10 along it, 1 deep. The same plane on the far side of the cylinder
    /// faces outwards, and so does the refused plane flipped about either of its axes (Redefine
    /// Sketch Plane's Flip, Horizontal about y and Vertical about x): each wraps, and adds
    /// 8 × 10 × (21² - 20²) / 40 = 82 raised or removes 8 × 10 × (20² - 19²) / 40 = 78 sunk.
    #[test]
    fn a_sketch_facing_into_the_cylinder_is_refused_with_how_to_flip_it_and_wraps_once_flipped() {
        let circle = Loop2 { segs: vec![Seg2::Arc { center: Vec2::ZERO, radius: 20., start: 0., sweep: std::f64::consts::TAU }] };
        let cyl = solidcraft_kernel::extrude(&Plane::XY, &[Region2 { outer: circle, holes: vec![] }], 0., 40.).unwrap().remove(0);
        let regions =
            [Region2 { outer: Loop2::polygon(&[Vec2::new(-4., -5.), Vec2::new(4., -5.), Vec2::new(4., 5.), Vec2::new(-4., 5.)]), holes: vec![] }];
        // The plane y = -20 with its normal along +Y, towards the axis.
        let at = Vec3::new(0., -20., 20.);
        let inward = Plane::new(at, -Vec3::X, Vec3::Z).unwrap();
        assert!(inward.normal().dot(Vec3::Y) > 0.5);
        let want = "invalid input: cylinder emboss: the sketch faces into the cylinder: its plane is tangent to the outside wall and is seen from inside it; flip the sketch so that it faces outwards (Redefine Sketch Plane onto the same plane, with Flip set to Horizontal or Vertical, or to None if the sketch is already flipped)";
        // Every case is tried, so a failure lists each one that got another answer.
        let mut wrong = Vec::new();
        for depth in [1., -1.] {
            let said = match infer_cylinder_emboss(&cyl, &inward, &regions, depth) {
                Ok(found) => format!("no refusal: {found:?}"),
                Err(e) => e.to_string(),
            };
            if said != want {
                wrong.push(format!("facing in, depth {depth}: {said}"));
            }
        }
        let outward = [
            ("the far side", Plane::new(Vec3::new(0., 20., 20.), -Vec3::X, Vec3::Z).unwrap()),
            ("flipped about y", Plane::new(at, Vec3::X, Vec3::Z).unwrap()),
            ("flipped about x", Plane::new(at, -Vec3::X, -Vec3::Z).unwrap()),
        ];
        for (name, plane) in &outward {
            for (depth, change) in [(1., 82.), (-1., -78.)] {
                let built = infer_cylinder_emboss(&cyl, plane, &regions, depth).and_then(|found| match found {
                    Some(_) => emboss_cylinder(&cyl, plane, &regions, depth),
                    None => Err(fail("no wall found")),
                });
                match built {
                    Ok(body) if body.validity().is_empty() && body.shell_count() == 1 && (volume(&body) - volume(&cyl) - change).abs() < 1e-6 => {}
                    Ok(body) => wrong.push(format!("{name}, depth {depth}: built {} instead of {change}", volume(&body) - volume(&cyl))),
                    Err(e) => wrong.push(format!("{name}, depth {depth}: {e}")),
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
    #[test]
    fn wrapped_nested_island_uses_its_enclosing_hole_patch() {
        let body = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10., 20.).unwrap();
        let mut ring = profile();
        ring.holes.push(Loop2::polygon(&[Vec2::new(-1., 6.), Vec2::new(1., 6.), Vec2::new(1., 9.), Vec2::new(-1., 9.)]));
        let island =
            Region2 { outer: Loop2::polygon(&[Vec2::new(-0.5, 6.5), Vec2::new(0.5, 6.5), Vec2::new(0.5, 8.5), Vec2::new(-0.5, 8.5)]), holes: vec![] };
        let before = body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
        for depth in [1., -1.] {
            for regions in [vec![ring.clone(), island.clone()], vec![island.clone(), ring.clone()]] {
                let result = emboss_cylinder(&body, &plane(), &regions, depth).unwrap();
                assert_eq!(result.shell_count(), 1);
                assert!(result.validity().is_empty());
                let after = result.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
                let expected = 16. * (depth + depth * depth / 20.);
                assert!((after - before - expected).abs() < 0.02, "{} vs {expected}", after - before);
                let mesh = result.mesh(&solidcraft_kernel::MeshTolerance::chord(0.001)).unwrap();
                for (s, raised) in [(0., true), (0.75, false), (1.5, true)] {
                    let radial = -Vec3::X * (s / 10.0_f64).det_sin() + Vec3::Y * (s / 10.0_f64).det_cos();
                    let radius = if depth > 0. { 10.5 } else { 9.5 };
                    assert_eq!(mesh.contains(radial * radius + Vec3::Z * 7.5), if depth > 0. { raised } else { !raised });
                }
            }
        }
    }

    #[test]
    fn exact_wrapped_rectangle_is_connected_and_has_radial_depth() {
        let body = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10., 20.).unwrap();
        for depth in [1., -1.] {
            let result = emboss_cylinder(&body, &plane(), &[profile()], depth).unwrap();
            assert_eq!(result.shell_count(), 1);
            assert!(result.validity().is_empty());
            let before = body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
            let after = result.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
            let expected = if depth > 0. { 21. } else { -19. };
            assert!((after - before - expected).abs() < 0.02, "{} vs {expected}", after - before);
            let mesh = result.mesh(&solidcraft_kernel::MeshTolerance::chord(0.001)).unwrap();
            for s in [-1.5, 0., 1.5] {
                let radial = -Vec3::X * (s / 10.0_f64).det_sin() + Vec3::Y * (s / 10.0_f64).det_cos();
                assert_eq!(mesh.contains(radial * (if depth > 0. { 10.5 } else { 9.5 }) + Vec3::Z * 7.5), depth > 0.);
            }
        }
    }

    /// A small wrapped rectangle on a cylinder far from the origin builds as it does at the
    /// origin: its side walls stay square to the axis or along it, and it adds the same volume.
    #[test]
    fn a_small_wrap_far_from_the_origin_builds_as_at_the_origin() {
        let small =
            Region2 { outer: Loop2::polygon(&[Vec2::new(-0.1, 7.), Vec2::new(0.1, 7.), Vec2::new(0.1, 7.3), Vec2::new(-0.1, 7.3)]), holes: vec![] };
        let change = |d: f64, depth: f64| {
            let o = Vec3::new(d, d, d);
            let body = solidcraft_kernel::cylinder(o, Vec3::Z, 10., 20.).unwrap();
            let plane = Plane::new(o + Vec3::Y * 10., -Vec3::X, Vec3::Z).unwrap();
            let result = emboss_cylinder(&body, &plane, std::slice::from_ref(&small), depth).unwrap_or_else(|e| panic!("{d:e}, depth {depth}: {e}"));
            assert!(result.validity().is_empty(), "{d:e}, depth {depth}");
            for f in 0..result.face_count() {
                if let Some(Surf::Plane { n, .. }) = face_surf(&result, f) {
                    assert!(n.z.abs() < 1e-12 || n.z.abs() > 1. - 1e-12, "{d:e}, depth {depth}: wall normal {n:?}");
                }
            }
            volume(&result) - volume(&body)
        };
        for depth in [0.1, -0.1] {
            let near = change(0., depth);
            for d in [1e5, 1e6, 1e7] {
                let far = change(d, depth);
                assert!((far - near).abs() < 1e-6 * near.abs(), "{d:e}, depth {depth}: {far} vs {near}");
            }
        }
    }

    #[test]
    fn wrapped_holes_and_concave_profiles_preserve_material_on_rotated_axes() {
        let origin = Vec3::new(123.0, -456.0, 789.0);
        let axis = Vec3::X;
        let radial = Vec3::Y;
        let tangent = Vec3::Z;
        let body = solidcraft_kernel::cylinder(origin, axis, 10.0, 20.0).unwrap();
        let plane = Plane::new(origin + radial * 10.0, tangent, axis).unwrap();
        let mut holed = profile();
        holed.holes.push(Loop2::polygon(&[Vec2::new(-1., 6.), Vec2::new(1., 6.), Vec2::new(1., 9.), Vec2::new(-1., 9.)]));
        let concave = Region2 {
            outer: Loop2::polygon(&[
                Vec2::new(-2., 5.),
                Vec2::new(2., 5.),
                Vec2::new(2., 7.),
                Vec2::new(0., 7.),
                Vec2::new(0., 10.),
                Vec2::new(-2., 10.),
            ]),
            holes: vec![],
        };
        for profile in [holed, concave] {
            for depth in [1., -1.] {
                let result = emboss_cylinder_at(&body, origin + radial * 10.0 + axis * 7.5, &plane, std::slice::from_ref(&profile), depth).unwrap();
                assert_eq!(result.shell_count(), 1);
                let before = body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
                let after = result.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
                let want = profile.area().abs() * (depth + depth * depth / 20.0);
                assert!((after - before - want).abs() < 0.02, "{} vs {want}", after - before);
                let point = |s: f64, z: f64, r: f64| origin + axis * z + (radial * (s / 10.0).det_cos() + tangent * (s / 10.0).det_sin()) * r;
                let mesh = result.mesh(&solidcraft_kernel::MeshTolerance::chord(0.001)).unwrap();
                for (s, z) in [(-1.5, 7.5), (1.5, 7.5), (0.5, 6.5)] {
                    let material = profile.contains(Vec2::new(s, z));
                    assert_eq!(mesh.contains(point(s, z, if depth > 0. { 10.5 } else { 9.5 })), if depth > 0. { material } else { !material });
                }
                let imported = solidcraft_kernel::step_import(&solidcraft_kernel::step_export(&[&result], "wrapped cylinder").unwrap()).unwrap();
                assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
                assert_eq!(imported.bodies.len(), 1);
                let round = imported.bodies.first().unwrap();
                assert!(round.body.validity().is_empty());
                let roundmesh = round.body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.001)).unwrap();
                assert_eq!(roundmesh.contains(point(-1.5, 7.5, if depth > 0. { 10.5 } else { 9.5 })), depth > 0.);
                let cut = solidcraft_kernel::boolean(
                    &round.body,
                    &solidcraft_kernel::box_solid(origin + Vec3::new(5., -20., -20.), origin + Vec3::new(10., 20., 20.)).unwrap(),
                    solidcraft_kernel::BoolOp::Cut,
                )
                .unwrap()
                .unwrap();
                assert!(!cut.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap().contains(point(-1.5, 7.5, 9.0)));
            }
        }
    }

    /// #31715: a hundred profiles wrap a cylinder, as a flat face takes them.
    #[test]
    fn a_hundred_profiles_wrap_a_cylinder() {
        let shaft = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10., 20.).unwrap();
        let squares: Vec<Region2> = (0..100)
            .map(|i| {
                let (x, y) = (-10. + 2. * f64::from(i % 10), 2. + 1.6 * f64::from(i / 10));
                let corners = [Vec2::new(x, y), Vec2::new(x + 1., y), Vec2::new(x + 1., y + 1.), Vec2::new(x, y + 1.)];
                Region2 { outer: Loop2::polygon(&corners), holes: vec![] }
            })
            .collect();
        let made = emboss_cylinder(&shaft, &plane(), &squares, 0.5).unwrap();
        assert!(volume(&made) > volume(&shaft) + 40.);
    }

    #[test]
    fn sleeve_depth_and_hostile_profiles_refuse_changes_atomically() {
        let outer = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10., 20.).unwrap();
        let inner = solidcraft_kernel::cylinder(-Vec3::Z, Vec3::Z, 8., 22.).unwrap();
        let sleeve = solidcraft_kernel::boolean(&outer, &inner, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        let good = emboss_cylinder(&sleeve, &plane(), &[profile()], -1.).unwrap();
        assert_eq!(good.shell_count(), 1);
        let before = solidcraft_kernel::step_export(&[&sleeve], "unchanged").unwrap();
        let mut cap = profile();
        cap.outer = Loop2::polygon(&[Vec2::new(-2., 19.), Vec2::new(2., 19.), Vec2::new(2., 21.), Vec2::new(-2., 21.)]);
        // A circle wraps (#5358); a profile crossing itself does not.
        let circle = Region2 { outer: Loop2::circle(Vec2::new(0., 7.5), 1.), holes: vec![] };
        assert_eq!(emboss_cylinder(&sleeve, &plane(), &[circle], 1.).unwrap().shell_count(), 1);
        let mut crossing = profile();
        crossing.outer = Loop2::polygon(&[Vec2::new(-2., 5.), Vec2::new(2., 10.), Vec2::new(-2., 10.), Vec2::new(2., 5.)]);
        for (profiles, d) in [(vec![profile()], -2.), (vec![cap], 1.), (vec![crossing], 1.), (vec![profile()], f64::NAN), (vec![profile(); 4097], 1.)]
        {
            assert!(emboss_cylinder(&sleeve, &plane(), &profiles, d).is_err());
        }
        // A pick anywhere on the exterior wall identifies it (#3782); one on the bore does not.
        assert!(emboss_cylinder_at(&sleeve, -Vec3::Y * 10. + Vec3::Z * 7.5, &plane(), &[profile()], 1.).is_ok());
        assert!(emboss_cylinder_at(&sleeve, -Vec3::Y * 8. + Vec3::Z * 7.5, &plane(), &[profile()], 1.).is_err());
        assert!(emboss_cylinder_at(&sleeve, -Vec3::Y * 10. + Vec3::Z * 20., &plane(), &[profile()], 1.).is_err());
        assert_eq!(solidcraft_kernel::step_export(&[&sleeve], "unchanged").unwrap(), before);
    }

    /// Where a complete cylinder's wall face has its seam is a detail of how the body was built:
    /// profiles inside the wall wrap wherever they lie round it, across the seam as well
    /// (tangency-labs/solidcore#3409). A Ø174 cylinder 205 long, extruded both ways from a circle
    /// on the XZ plane so that the XY plane touches it, and the same with a Ø120 bore, are
    /// embossed and debossed 15 deep by two 40 tall outlines 281 wide together, and by one outline
    /// as wide, slid a whole turn round the wall (the issue's offsets 4.9, 5 and 10 among them).
    /// Profiles clear of the outer wall's seam keep it where it was; the others cross it.
    #[test]
    fn a_complete_wall_wraps_profiles_across_its_seam() {
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let ring = |bore: Option<f64>| Region2 {
            outer: Loop2::circle(Vec2::new(0., -87.), 87.),
            holes: bore.map(|b| Loop2::circle(Vec2::new(0., -87.), b)).into_iter().collect(),
        };
        let rect = |x0: f64, x1: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(x0, -20.), Vec2::new(x1, -20.), Vec2::new(x1, 20.), Vec2::new(x0, 20.)]),
            holes: vec![],
        };
        // The wall point at sketch x (arc length from the line the sketch touches), height y and
        // radius `rho` about the axis, the line x = 0, z = -87.
        let at = |x: f64, y: f64, r: f64, rho: f64| Vec3::new(rho * (x / r).det_sin(), y, -87. + rho * (x / r).det_cos());
        let mut crossed = 0;
        // The wall's radius, the bore if any, and the height of the sketch plane touching that wall.
        for (r, bore, height) in [(87., None, 0.), (60., Some(60.), -27.)] {
            let body = solidcraft_kernel::extrude(&xz, &[ring(bore)], -102.5, 102.5).unwrap().remove(0);
            let before = volume(&body);
            let (base_faces, base_edges, base_vertices) = (body.face_count(), body.edge_count(), body.vertex_count());
            let sketch = Plane::new(Vec3::Z * height, Vec3::X, Vec3::Y).unwrap();
            let turn = std::f64::consts::TAU * r;
            // The outer wall's seam, at sketch x `seam` (and a turn on): its window is the turn
            // centred opposite it.
            let seam_points: Vec<Vec3> = record(&body).unwrap().vertices.iter().map(|v| Vec3::from(v.point)).collect();
            let seam = seam_points.iter().map(|p| r * p.x.det_atan2(p.z + 87.)).find(|_| bore.is_none());
            let offsets = [4.9, 5., 10.].into_iter().chain((0..8).map(|k| f64::from(k) * turn / 8. - turn / 2.));
            for (offset, depth) in offsets.flat_map(|o| [(o, -15.), (o, 15.)]) {
                // Positive depth is out of the material: away from the axis outside, towards it in
                // the bore. Each outline adds or takes the ring between `r` and `rr` over its angle.
                let rr = if bore.is_none() { r + depth } else { r - depth };
                let per_area = depth.signum() * (rr * rr - r * r).abs() / (2. * r);
                for (regions, faces, edges, vertices) in [
                    (vec![rect(offset - 140.5, offset - 5.), rect(offset + 5., offset + 140.5)], 10, 24, 16),
                    (vec![rect(offset - 140.5, offset + 140.5)], 5, 12, 8),
                ] {
                    let case = format!("r {r}, offset {offset}, depth {depth}, {} outlines", regions.len());
                    let result = emboss_cylinder_at(&body, at(0., 50., r, r), &sketch, &regions, depth).unwrap_or_else(|e| panic!("{case}: {e}"));
                    assert!(result.validity().is_empty(), "{case}");
                    assert_eq!(result.shell_count(), 1, "{case}");
                    let counts = (result.face_count(), result.edge_count(), result.vertex_count());
                    assert_eq!(counts, (base_faces + faces, base_edges + edges, base_vertices + vertices), "{case}");
                    let want = regions.iter().map(|g| g.area().abs() * per_area).sum::<f64>();
                    // SMLib's measure is within 2e-7 of an analytic solid's volume, for each body.
                    let got = volume(&result) - before;
                    assert!((got - want).abs() < 4e-7 * before, "{case}: {got} vs {want}");
                    // Material where each outline is (raised) or is not (sunk), half way to `rr`,
                    // and the other way past the outlines' ends and between the two.
                    let mesh = result.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
                    let rho = 0.5 * (r + rr);
                    let raised = depth > 0.;
                    for g in &regions {
                        let (lo, hi) =
                            g.outer.segs.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), s| (a.min(s.start().x), b.max(s.start().x)));
                        assert_eq!(mesh.contains(at(0.5 * (lo + hi), 0., r, rho)), raised, "{case}: inside an outline");
                    }
                    for x in [offset - 143., offset + 143.].into_iter().chain((regions.len() == 2).then_some(offset)) {
                        assert_eq!(mesh.contains(at(x, 0., r, rho)), !raised, "{case}: off the outlines at {x}");
                    }
                    let Some(seam) = seam else { continue };
                    let centre = (seam - 0.5 * turn) - turn * ((seam - 0.5 * turn) / turn).round();
                    let clear = offset - 140.5 > centre - 0.5 * turn && offset + 140.5 < centre + 0.5 * turn;
                    let points: Vec<Vec3> = record(&result).unwrap().vertices.iter().map(|v| Vec3::from(v.point)).collect();
                    let kept = seam_points.iter().all(|p| points.iter().any(|q| q.dist(*p) < 1e-9));
                    assert_eq!(kept, clear, "{case}: the seam stays only where the profiles keep clear of it");
                    crossed += usize::from(!clear);
                }
            }
        }
        assert!(crossed > 0);
    }

    /// A cup (a Ø80 ring 100 tall on a Ø74 floor 3 thick: three planes across the axis, so not a
    /// plain cylinder or sleeve) is the same at any turn about its axis, so a profile across its
    /// outer wall's seam is wrapped onto the cup turned clear of it, as on a tube (#32002). Two
    /// 20 by 20 outlines, one across the seam and one well away, are embossed and debossed 1 deep.
    #[test]
    fn a_cup_wall_wraps_profiles_across_its_seam() {
        let r = 40.;
        let xy = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
        let ring = Region2 { outer: Loop2::circle(Vec2::ZERO, r), holes: vec![Loop2::circle(Vec2::ZERO, 37.)] };
        let floor = Region2 { outer: Loop2::circle(Vec2::ZERO, 37.), holes: vec![] };
        let wall = solidcraft_kernel::extrude(&xy, &[ring], 0., 100.).unwrap().remove(0);
        let floor = solidcraft_kernel::extrude(&xy, &[floor], 0., 3.).unwrap().remove(0);
        let cup = solidcraft_kernel::boolean(&wall, &floor, solidcraft_kernel::BoolOp::Union).unwrap().unwrap();
        let rec = record(&cup).unwrap();
        let caps = (0..rec.faces.len()).filter(|f| matches!(surf_of(&rec, *f), Some(Surf::Plane { .. }))).count();
        assert!(caps >= 3, "a cup, not a sleeve: {caps} planes");
        let before = volume(&cup);
        let base_faces = cup.face_count();
        // The outer wall's seam, at angle `seam` about the axis; the sketch touches the wall a
        // radian on, so the seam is at sketch x = -r.
        let seam = rec
            .vertices
            .iter()
            .map(|v| Vec3::from(v.point))
            .find(|p| (Vec2::new(p.x, p.y).len() - r).abs() < 1e-6)
            .map(|p| p.y.det_atan2(p.x))
            .unwrap();
        let phi = seam + 1.;
        let (d, t) = (Vec3::new(phi.det_cos(), phi.det_sin(), 0.), Vec3::new(-phi.det_sin(), phi.det_cos(), 0.));
        let sketch = Plane::new(d * r, t, Vec3::Z).unwrap();
        // The wall point at sketch x, height y and radius `rho` about the axis.
        let at = |x: f64, y: f64, rho: f64| {
            let a = phi + x / r;
            Vec3::new(rho * a.det_cos(), rho * a.det_sin(), y)
        };
        let rect = |x0: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(x0, 40.), Vec2::new(x0 + 20., 40.), Vec2::new(x0 + 20., 60.), Vec2::new(x0, 60.)]),
            holes: vec![],
        };
        for depth in [-1., 1.] {
            let rr = r + depth;
            let per_area = depth.signum() * (rr * rr - r * r).abs() / (2. * r);
            // Across the seam, with one away from it; and one alone clear of it, as before.
            for regions in [vec![rect(-r - 10.), rect(20.)], vec![rect(20.)]] {
                let case = format!("depth {depth}, {} outlines", regions.len());
                let result = emboss_cylinder_at(&cup, at(30., 50., r), &sketch, &regions, depth).unwrap_or_else(|e| panic!("{case}: {e}"));
                assert!(result.validity().is_empty(), "{case}");
                assert_eq!(result.shell_count(), 1, "{case}");
                assert_eq!(result.face_count(), base_faces + 5 * regions.len(), "{case}");
                let want = regions.iter().map(|g| g.area().abs() * per_area).sum::<f64>();
                let got = volume(&result) - before;
                assert!((got - want).abs() < 4e-7 * before, "{case}: {got} vs {want}");
                // A saved pick on the seam still names the wall: no other face is on its cylinder.
                let on_seam =
                    emboss_cylinder_at(&cup, at(-r, 50., r), &sketch, &regions, depth).unwrap_or_else(|e| panic!("{case}, picked on the seam: {e}"));
                assert!((volume(&on_seam) - volume(&result)).abs() < 4e-7 * before, "{case}, picked on the seam");
                let mesh = result.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
                let rho = r + 0.5 * depth;
                for x in regions.iter().map(|g| g.outer.segs[0].start().x + 10.) {
                    assert_eq!(mesh.contains(at(x, 50., rho)), depth > 0., "{case}: inside the outline at {x}");
                }
                assert_eq!(mesh.contains(at(0., 50., rho)), depth < 0., "{case}: between the outlines");
            }
        }
    }

    /// The face of `body` on the surface `which` picks.
    fn face_where(body: &Body, which: impl Fn(Surf) -> bool) -> usize {
        let rec = record(body).unwrap();
        (0..rec.faces.len()).find(|f| surf_of(&rec, *f).is_some_and(&which)).unwrap()
    }

    #[test]
    fn the_face_reads_give_the_surfaces_the_record_gives() {
        // Planes, a bore (concave cylinder) and an outer wall (convex cylinder): the body's own
        // face reads give each face the surface and side its record gives, face for face.
        let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(40., 40., 40.)).unwrap();
        let tool = solidcraft_kernel::cylinder(Vec3::new(20., 0., 40.), Vec3::Y, 15., 40.).unwrap();
        let trough = solidcraft_kernel::boolean(&block, &tool, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        let rod = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 20., 40.).unwrap();
        for body in [&block, &trough, &rod] {
            let rec = record(body).unwrap();
            assert_eq!(brep_face_count(body).unwrap(), rec.faces.len());
            for f in 0..rec.faces.len() {
                assert_eq!(format!("{:?}", face_surf(body, f)), format!("{:?}", surf_of(&rec, f)), "face {f}");
            }
        }
        assert!(has_cylinder_emboss_wall(&trough).unwrap() && has_cylinder_emboss_wall(&rod).unwrap());
        assert!(!has_cylinder_emboss_wall(&block).unwrap());
    }

    fn square(h: f64) -> Region2 {
        Region2 { outer: Loop2::polygon(&[Vec2::new(-h, -h), Vec2::new(h, -h), Vec2::new(h, h), Vec2::new(-h, h)]), holes: vec![] }
    }

    #[test]
    fn projected_emboss_on_a_plane_adds_and_removes_the_prism() {
        let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(40., 40., 20.)).unwrap();
        let top = face_where(&block, |s| matches!(s, Surf::Plane { n, .. } if n.z > 0.5));
        let at = emboss_anchor(&block, top, Vec3::new(20., 20., 20.0005)).unwrap();
        assert!((at.z - 20.).abs() < 1e-12);
        // The sketch floats above the face: the profile is projected down onto it.
        let sketch = Plane::new(Vec3::new(20., 20., 30.), Vec3::X, Vec3::Y).unwrap();
        let v = volume(&block);
        for depth in [2., -2.] {
            let result = emboss_project_face(&block, top, at, &sketch, &[square(5.)], depth).unwrap();
            assert_eq!(result.shell_count(), 1);
            assert!((volume(&result) - v - 200. * depth.signum()).abs() < 1e-4, "{depth}: {}", volume(&result) - v);
        }
        // A profile hanging over the face's edge (sketch x 15..25 is x 35..45 on a 40 wide
        // face) is refused, not cut short at the edge.
        let over =
            Region2 { outer: Loop2::polygon(&[Vec2::new(15., -5.), Vec2::new(25., -5.), Vec2::new(25., 5.), Vec2::new(15., 5.)]), holes: vec![] };
        let under =
            Region2 { outer: Loop2::polygon(&[Vec2::new(-25., -5.), Vec2::new(-15., -5.), Vec2::new(-15., 5.), Vec2::new(-25., 5.)]), holes: vec![] };
        let refusal = "invalid input: emboss: the sketch is not fitting the selected target face. Either scale the face up or the sketch down";
        for depth in [2., -2.] {
            let e = emboss_project_face(&block, top, at, &sketch, &[square(5.), over.clone()], depth).unwrap_err();
            assert_eq!(e.to_string(), format!("{refusal} (profile 2 of 2 lies off it)"));
            let e = emboss_project_face(&block, top, at, &sketch, &[over.clone(), under.clone()], depth).unwrap_err();
            assert_eq!(e.to_string(), format!("{refusal} (profiles 1 and 2 of 2 lie off it)"));
        }
    }

    #[test]
    fn projected_emboss_on_concave_and_convex_cylinders() {
        // A trough: a box with a cylinder cut along y from its top.
        let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(40., 40., 40.)).unwrap();
        let tool = solidcraft_kernel::cylinder(Vec3::new(20., 0., 40.), Vec3::Y, 15., 40.).unwrap();
        let trough = solidcraft_kernel::boolean(&block, &tool, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        let inner = face_where(&trough, |s| matches!(s, Surf::Cylinder { convex: false, .. }));
        let at = emboss_anchor(&trough, inner, Vec3::new(20., 20., 25.)).unwrap();
        let sketch = Plane::new(Vec3::new(20., 20., 45.), Vec3::X, Vec3::Y).unwrap();
        let cyl = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 20., 40.).unwrap();
        let wall = face_where(&cyl, |s| matches!(s, Surf::Cylinder { convex: true, .. }));
        let side = Plane::new(Vec3::new(25., 0., 20.), -Vec3::Y, Vec3::Z).unwrap();
        for (body, face, at, sketch) in [(&trough, inner, at, &sketch), (&cyl, wall, Vec3::new(20., 0., 20.), &side)] {
            let v = volume(body);
            // A 6 x 6 patch 1 deep on a wall of radius 15 or 20: about 36 either way.
            for depth in [1., -1.] {
                let result = emboss_project_face(body, face, at, sketch, &[square(3.)], depth).unwrap();
                assert_eq!(result.shell_count(), 1);
                let change = (volume(&result) - v) * depth.signum();
                assert!((30.0..42.0).contains(&change), "{depth}: {change}");
            }
        }
        assert!(emboss_project_face(&cyl, 99, Vec3::new(20., 0., 20.), &side, &[square(3.)], 1.).is_err());
        // The trough's wall is half a turn, 23.6 either side of its bottom: a square laid from
        // 20 to 26 round it hangs off its edge.
        let past =
            Region2 { outer: Loop2::polygon(&[Vec2::new(20., -3.), Vec2::new(26., -3.), Vec2::new(26., 3.), Vec2::new(20., 3.)]), holes: vec![] };
        let e = emboss_project_face(&trough, inner, at, &sketch, &[past], -1.).unwrap_err();
        assert!(e.to_string().contains("not fitting the selected target face"), "{e}");
        // Laid from 1 to 23 round it, its arc fits, but projected square to the wall at 12 its far
        // end lands at 12 / 15 + asin(11 / 15) = 1.62 rad, past the edge at π / 2.
        let wide =
            Region2 { outer: Loop2::polygon(&[Vec2::new(1., -3.), Vec2::new(23., -3.), Vec2::new(23., 3.), Vec2::new(1., 3.)]), holes: vec![] };
        let e = emboss_project_face(&trough, inner, at, &sketch, &[wide], 1.).unwrap_err();
        assert!(e.to_string().contains("not fitting the selected target face"), "{e}");
    }

    /// #41427: on a radius-20 wall 30° wide that runs on into flats, a square past the wall's edge
    /// is refused, also where a notch or an earlier emboss gives the wall more than four edges. It
    /// used to be built inside the block, under the flat, in part or whole. One on the wall is
    /// raised as before: the added section is that of the test below, 3 tall.
    #[test]
    fn a_projected_emboss_past_the_edge_of_a_notched_wall_is_refused() {
        let end = |deg: f64, along: f64| {
            let (s, c) = deg.to_radians().det_sin_cos();
            Vec2::new(20. * c + along * s, 20. * s - along * c)
        };
        let (right, left) = (end(75., 0.), end(105., 0.));
        let (far_right, far_left) = (end(75., 20.), end(105., -20.));
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let (low_left, low_right) = (Vec2::new(far_left.x, -10.), Vec2::new(far_right.x, -10.));
        let outline = Loop2 {
            segs: vec![
                Seg2::Arc { center: Vec2::ZERO, radius: 20., start: 75f64.to_radians(), sweep: 30f64.to_radians() },
                line(left, far_left),
                line(far_left, low_left),
                line(low_left, low_right),
                line(low_right, far_right),
                line(far_right, right),
            ],
        };
        let ground = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
        let plain = solidcraft_kernel::extrude(&ground, &[Region2 { outer: outline, holes: vec![] }], 0., 12.).unwrap().remove(0);
        let cutter = solidcraft_kernel::box_solid(Vec3::new(-2., 15., 10.), Vec3::new(2., 25., 14.)).unwrap();
        let notched = solidcraft_kernel::boolean(&plain, &cutter, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        // The sketch stands 5 off the wall, so the squares are projected onto it, not wrapped.
        let sketch = Plane::new(Vec3::new(0., 25., 6.), -Vec3::X, Vec3::Z).unwrap();
        let at = Vec3::new(0., 20., 2.);
        let wall_of = |b: &Body| face_where(b, |s| matches!(s, Surf::Cylinder { r, convex: true, .. } if (r - 20.).abs() < 1e-9));
        let square_at = |x: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(x - 1.5, -1.5), Vec2::new(x + 1.5, -1.5), Vec2::new(x + 1.5, 1.5), Vec2::new(x - 1.5, 1.5)]),
            holes: vec![],
        };
        let labelled = emboss_project_face(&plain, wall_of(&plain), at, &sketch, &[square_at(0.)], 0.5).unwrap();
        let quarter = |r: f64, y: f64| 0.5 * (y * (r * r - y * y).sqrt() + r * r * (y / r).det_asin());
        let want = 3. * 2. * (quarter(20.5, 1.5) - quarter(20., 1.5));
        for (name, body) in [("plain", &plain), ("notched", &notched), ("labelled", &labelled)] {
            let wall = wall_of(body);
            // The wall ends 20 · 15° = 5.236 round from its middle.
            for depth in [0.5, -0.5] {
                for x in [-8., 8., -4.5, 4.5, 4.5 + 2. * std::f64::consts::TAU * 20.] {
                    let e = emboss_project_face(body, wall, at, &sketch, &[square_at(x)], depth).map(|b| volume(&b) - volume(body));
                    let e = e.expect_err(&format!("{name}, square at {x}, depth {depth}: built")).to_string();
                    assert!(e.contains("not fitting the selected target face"), "{name}, {x}, {depth}: {e}");
                }
            }
            // Two whole turns round the axis lead to the same place.
            for x in [-3.5, 3.5, 3.5 + 2. * std::f64::consts::TAU * 20.] {
                let raised = emboss_project_face(body, wall, at, &sketch, &[square_at(x)], 0.5).unwrap();
                let added = volume(&raised) - volume(body);
                assert!((added - want).abs() < 1e-4 * want, "{name}, {x}: added {added}, want {want}");
            }
        }
    }

    /// solidcore#3431: a rectangle `2 w` wide and 4 tall on a plane tangent to a radius-30 wall,
    /// embossed `d` deep, keeps its straight ends however far the wall falls from the plane at
    /// them (7.6 at w = 20). The added section is ∫ (√((30 + d)² − y²) − √(30² − y²)) dy over
    /// |y| ≤ w, 4 tall.
    #[test]
    fn a_projected_emboss_reaches_the_wall_at_a_wide_profiles_ends() {
        let cyl = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 30., 20.).unwrap();
        let wall = face_where(&cyl, |s| matches!(s, Surf::Cylinder { convex: true, .. }));
        let sketch = Plane::new(Vec3::new(30., 0., 10.), Vec3::Y, Vec3::Z).unwrap();
        let quarter = |r: f64, y: f64| 0.5 * (y * (r * r - y * y).sqrt() + r * r * (y / r).det_asin());
        for (w, d) in [(20., 0.5), (2., 0.5), (20., 3.), (25., -3.)] {
            let rect =
                Region2 { outer: Loop2::polygon(&[Vec2::new(-w, -2.), Vec2::new(w, -2.), Vec2::new(w, 2.), Vec2::new(-w, 2.)]), holes: vec![] };
            let want = 4. * 2. * (quarter(30. + d, w) - quarter(30., w));
            let result = emboss_project_face(&cyl, wall, Vec3::new(30., 0., 10.), &sketch, &[rect], d).unwrap();
            let added = volume(&result) - volume(&cyl);
            assert!((added - want).abs() < 1e-4 * want.abs(), "w {w}, d {d}: added {added}, want {want}");
        }
        // 58 wide and 10 deep, past the ring's inner circle (r 28) on the overlap side: it builds.
        let (w, d) = (29., 10.);
        let rect = Region2 { outer: Loop2::polygon(&[Vec2::new(-w, -2.), Vec2::new(w, -2.), Vec2::new(w, 2.), Vec2::new(-w, 2.)]), holes: vec![] };
        let want = 4. * 2. * (quarter(30. + d, w) - quarter(30., w));
        let result = emboss_project_face(&cyl, wall, Vec3::new(30., 0., 10.), &sketch, &[rect], d).unwrap();
        let added = volume(&result) - volume(&cyl);
        assert!((added - want).abs() < 1e-4 * want, "w {w}, d {d}: added {added}, want {want}");
        // 70 wide, its ends would pass the wall: refused, not cut short.
        let wide =
            Region2 { outer: Loop2::polygon(&[Vec2::new(-35., -2.), Vec2::new(35., -2.), Vec2::new(35., 2.), Vec2::new(-35., 2.)]), holes: vec![] };
        let e = emboss_project_face(&cyl, wall, Vec3::new(30., 0., 10.), &sketch, &[wide], 0.5).unwrap_err();
        assert!(e.to_string().contains("not fitting the selected target face"), "{e}");
    }

    #[test]
    fn projected_cylinder_emboss_stays_on_the_selected_wall_and_within_reach() {
        // A stepped shaft: radius 10 up to z 10, radius 15 above it.
        let lower = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10., 10.).unwrap();
        let upper = solidcraft_kernel::cylinder(Vec3::new(0., 0., 10.), Vec3::Z, 15., 10.).unwrap();
        let shaft = solidcraft_kernel::boolean(&lower, &upper, solidcraft_kernel::BoolOp::Union).unwrap().unwrap();
        let wall = face_where(&shaft, |s| matches!(s, Surf::Cylinder { r, convex: true, .. } if (r - 10.).abs() < 1e-9));
        let sketch = Plane::new(Vec3::new(10., 0., 0.), Vec3::Y, Vec3::Z).unwrap();
        let at = Vec3::new(10., 0., 5.);
        let square_at = |z: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(-2., z - 2.), Vec2::new(2., z - 2.), Vec2::new(2., z + 2.), Vec2::new(-2., z + 2.)]),
            holes: vec![],
        };
        let v = volume(&shaft);
        let result = emboss_project_face(&shaft, wall, at, &sketch, &[square_at(5.)], -1.).unwrap();
        let removed = v - volume(&result);
        assert!((14.0..18.0).contains(&removed), "{removed}");
        // A profile above the step lies off the wall: it is refused rather than cut into the
        // wider section as a closed cavity.
        let e = emboss_project_face(&shaft, wall, at, &sketch, &[square_at(5.), square_at(15.)], -1.).unwrap_err();
        assert!(e.to_string().contains("not fitting the selected target face"), "{e}");
        // So is one whose centre is on the wall (z 9) but whose top (z 11) is past the step.
        let e = emboss_project_face(&shaft, wall, at, &sketch, &[square_at(9.)], -1.).unwrap_err();
        assert!(e.to_string().contains("not fitting the selected target face"), "{e}");
        // Flush with the step (z 6..10) still fits.
        assert!(emboss_project_face(&shaft, wall, at, &sketch, &[square_at(8.)], -1.).is_ok());
        // A depth the prisms cannot reach is refused, not cut short.
        let cyl = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10., 40.).unwrap();
        let side = face_where(&cyl, |s| matches!(s, Surf::Cylinder { convex: true, .. }));
        let e = emboss_project_face(&cyl, side, at, &sketch, &[square_at(5.)], 20.).unwrap_err();
        assert!(e.to_string().contains("radius"), "{e}");
    }

    /// #21567: a profile on a wall that the floor of the cut, or the top of the raised shape, is
    /// too small for is refused as that, not as off the face. Projected square to a wall of radius
    /// `r`, a point `s` round from the profile's middle lands on the wall while `s <= r`, and on
    /// the floor or the top, `d` towards the axis, while `s <= r - d`.
    #[test]
    fn a_projected_emboss_on_the_wall_but_past_its_floor_or_top_says_so() {
        let fix = "Either make the depth smaller or scale the sketch down";
        let on = "invalid input: emboss: the sketch is on the selected target face, but at this depth the";
        let floor = format!("{on} floor of the cut is too small for the sketch. {fix}");
        let top = format!("{on} top of the raised shape is too small for the sketch. {fix}");
        let off = "invalid input: emboss: the sketch is not fitting the selected target face. Either scale the face up or the sketch down";
        let rect = |x0: f64, x1: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(x0, -2.), Vec2::new(x1, -2.), Vec2::new(x1, 2.), Vec2::new(x0, 2.)]),
            holes: vec![],
        };
        // An outside wall of radius 30, sunk 3: the floor's radius is 27. Each profile is laid
        // at its own middle: 58 wide (s = 29) it is on the wall and past the floor, 4 wide it
        // fits both, and 70 wide (s = 35) it is off the wall, sunk or raised.
        let cyl = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 30., 20.).unwrap();
        let wall = face_where(&cyl, |s| matches!(s, Surf::Cylinder { convex: true, .. }));
        let sketch = Plane::new(Vec3::new(30., 0., 10.), Vec3::Y, Vec3::Z).unwrap();
        let refused = |regions: &[Region2], depth: f64| {
            emboss_project_face(&cyl, wall, Vec3::new(30., 0., 10.), &sketch, regions, depth).map(|b| volume(&b)).unwrap_err().to_string()
        };
        let (wide, small, wide_too, wider) = (rect(-29., 29.), rect(60., 64.), rect(100., 158.), rect(200., 270.));
        assert_eq!(refused(std::slice::from_ref(&wide), -3.), format!("{floor} (profile 1 of 1 runs past the floor)"));
        assert_eq!(refused(&[wide.clone(), small.clone(), wide_too], -3.), format!("{floor} (profiles 1 and 3 of 3 run past the floor)"));
        for depth in [-3., 3.] {
            assert_eq!(refused(std::slice::from_ref(&wider), depth), format!("{off} (profile 1 of 1 lies off it)"));
        }
        // One off the wall is named alone: the one past the floor is not off the wall.
        assert_eq!(refused(&[wide, small, wider], -3.), format!("{off} (profile 3 of 3 lies off it)"));
        // A trough of radius 15, raised 3 towards its axis: the top's radius is 12. 26 wide
        // (s = 13) the profile is on the wall, whose edges are a quarter turn from its middle.
        let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(40., 40., 40.)).unwrap();
        let tool = solidcraft_kernel::cylinder(Vec3::new(20., 0., 40.), Vec3::Y, 15., 40.).unwrap();
        let trough = solidcraft_kernel::boolean(&block, &tool, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        let inner = face_where(&trough, |s| matches!(s, Surf::Cylinder { convex: false, .. }));
        let at = emboss_anchor(&trough, inner, Vec3::new(20., 20., 25.)).unwrap();
        let above = Plane::new(Vec3::new(20., 20., 45.), Vec3::X, Vec3::Y).unwrap();
        let e = emboss_project_face(&trough, inner, at, &above, &[rect(-13., 13.)], 3.).unwrap_err();
        assert_eq!(e.to_string(), format!("{top} (profile 1 of 1 runs past the top)"));
    }

    /// #21567, on a face that is no cylinder: the side of a cone of radius 30 at z = 0 and 15 at
    /// z = 40, so `r(z) = 30 - 0.375 z`, leaning from the axis by the angle whose cosine is
    /// `40 / sqrt(40² + 15²)`. The side offset by `d` along its normal is the cone of radius
    /// `r(z) + d / cos`. The sketch faces the side from +x, and its rectangle, |y| <= 20 and
    /// 18 <= z <= 22, is on the face: the cone's radius there is 23.25 to 21.75. Projected along
    /// x, the floor `d` under the face reaches under the rectangle while `21.75 - d / cos >= 20`,
    /// so up to `d = 1.75 cos = 1.6386`; so does the top `d` over the face of a hole of that shape.
    #[test]
    fn a_projected_emboss_on_a_cone_but_past_its_floor_or_top_says_so() {
        let fix = "Either make the depth smaller or scale the sketch down";
        let on = "invalid input: emboss: the sketch is on the selected target face, but at this depth the";
        let floor = format!("{on} floor of the cut is too small for the sketch. {fix}");
        let top = format!("{on} top of the raised shape is too small for the sketch. {fix}");
        let off = "invalid input: emboss: the sketch is not fitting the selected target face. Either scale the face up or the sketch down";
        let rect = |y0: f64, y1: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(y0, -2.), Vec2::new(y1, -2.), Vec2::new(y1, 2.), Vec2::new(y0, 2.)]),
            holes: vec![],
        };
        let section = Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(30., 0.), Vec2::new(15., 40.), Vec2::new(0., 40.)]), holes: vec![] };
        let upright = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let cone = solidcraft_kernel::revolve(&upright, &[section], Vec2::ZERO, Vec2::new(0., 1.), std::f64::consts::TAU).unwrap().remove(0);
        let block = solidcraft_kernel::box_solid(Vec3::new(-40., -40., 0.), Vec3::new(40., 40., 40.)).unwrap();
        let holed = solidcraft_kernel::boolean(&block, &cone, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        let at = Vec3::new(22.5, 0., 20.);
        let sketch = Plane::new(Vec3::new(50., 0., 20.), Vec3::Y, Vec3::Z).unwrap();
        let embossed = |body: &Body, regions: &[Region2], depth: f64| {
            let (distance, side) = body.nearest_face(at).unwrap();
            assert!(distance < 1e-9, "the pick is {distance} off the side");
            emboss_project_face(body, side, at, &sketch, regions, depth).map(|b| volume(&b) - volume(body))
        };
        // Along x over the rectangle, the volume between the cone and its offset by `d`.
        let cos = 40. / 1825f64.sqrt();
        let between = |d: f64| {
            let n = 400;
            let (dy, dz) = (40. / f64::from(n), 4. / f64::from(n));
            let x = |r: f64, y: f64| (r * r - y * y).max(0.).sqrt();
            let gap = |k: i32| {
                let (y, z) = (-20. + dy * (f64::from(k % n) + 0.5), 18. + dz * (f64::from(k / n) + 0.5));
                (x(30. - 0.375 * z + d / cos, y) - x(30. - 0.375 * z, y)).abs()
            };
            (0..n * n).map(gap).sum::<f64>() * dy * dz
        };
        // On the cone the raised shape lies outside the face and the cut inside it; in the hole
        // the raised shape lies inside the hole's face, as the cone's cut does.
        for (body, name, depth, offset) in
            [(&cone, "cone", 1., 1.), (&cone, "cone", -1., -1.), (&cone, "cone", -1.5, -1.5), (&holed, "hole", 1., -1.)]
        {
            let (change, want) = (embossed(body, &[rect(-20., 20.)], depth).unwrap(), between(offset) * depth.signum());
            assert!((change - want).abs() < 1e-4 * want.abs(), "{name}, depth {depth}: changed by {change}, want {want}");
        }
        // 1.8 is past 1.6386: the rectangle is on the face, and the refusal says what it does not fit.
        let e = embossed(&cone, &[rect(-20., 20.)], -1.8).unwrap_err();
        assert_eq!(e.to_string(), format!("{floor} (profile 1 of 1 runs past the floor)"));
        let e = embossed(&holed, &[rect(-20., 20.)], 1.8).unwrap_err();
        assert_eq!(e.to_string(), format!("{top} (profile 1 of 1 runs past the top)"));
        // A rectangle beside the cone, y from 32 to 38 past its radius of 30, is off the face at
        // any depth. With the rectangle that is on the face, only the one off the face is named.
        for depth in [-1., -1.8] {
            let e = embossed(&cone, &[rect(32., 38.)], depth).unwrap_err();
            assert_eq!(e.to_string(), format!("{off} (profile 1 of 1 lies off it)"), "depth {depth}");
        }
        let e = embossed(&cone, &[rect(-20., 20.), rect(32., 38.)], -1.8).unwrap_err();
        assert_eq!(e.to_string(), format!("{off} (profile 2 of 2 lies off it)"));
    }

    /// A bore is wrapped like an outside wall, raised towards the axis and sunk away from it
    /// (#16683): exact counts, the annular sector's volume, and the depths that refuse.
    #[test]
    fn a_bore_is_embossed_and_debossed_to_exact_geometry() {
        let outer = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10., 20.).unwrap();
        let hole = solidcraft_kernel::cylinder(-Vec3::Z, Vec3::Z, 8., 22.).unwrap();
        let tube = solidcraft_kernel::boolean(&outer, &hole, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        // Tangent to the bore at +Y, with x running towards -X: an asymmetric rectangle.
        let bore = Plane::new(Vec3::Y * 8., -Vec3::X, Vec3::Z).unwrap();
        let rect =
            Region2 { outer: Loop2::polygon(&[Vec2::new(-1., 5.), Vec2::new(3., 5.), Vec2::new(3., 10.), Vec2::new(-1., 10.)]), holes: vec![] };
        let volume = |b: &Body| b.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
        let before = volume(&tube);
        let (faces, edges, vertices) = (tube.face_count(), tube.edge_count(), tube.vertex_count());
        // Wrapped at the bore's radius 8: the width 4 is the angle 0.5, the height 5.
        let sector = |rr: f64| 5. * 0.5 * (rr * rr - 64.).abs() / 2.;
        let (inferred, at) = infer_cylinder_emboss(&tube, &bore, std::slice::from_ref(&rect), -1.).unwrap().unwrap();
        assert!(cylinder_emboss_anchor(&tube, inferred, at).unwrap().dist(at) < 1e-10);
        for (depth, rr) in [(-1., 9.), (1., 7.)] {
            let result = emboss_cylinder_at(&tube, at, &bore, std::slice::from_ref(&rect), depth).unwrap();
            assert_eq!(result.shell_count(), 1);
            assert!(result.validity().is_empty());
            // Four walls and the floor or top; their eight corners, twelve edges.
            assert_eq!((result.face_count(), result.edge_count(), result.vertex_count()), (faces + 5, edges + 12, vertices + 8));
            let change = volume(&result) - before;
            let want = if depth < 0. { -sector(rr) } else { sector(rr) };
            assert!((change - want).abs() < 0.02, "{change} vs {want}");
            let mesh = result.mesh(&solidcraft_kernel::MeshTolerance::chord(0.001)).unwrap();
            let point = |x: f64, z: f64, r: f64| -Vec3::X * r * (x / 8.).det_sin() + Vec3::Y * r * (x / 8.).det_cos() + Vec3::Z * z;
            for (x, inside) in [(2.5, true), (-0.5, true), (-2., false), (4., false)] {
                // Half way up the slot or boss, between the bore and its new surface.
                let probe = point(x, 7.5, 0.5 * (8. + rr));
                assert_eq!(mesh.contains(probe), if depth < 0. { !inside } else { inside });
            }
        }
        // Through the outer wall, or to the axis.
        for depth in [-2., -3., 8., 9.] {
            assert!(emboss_cylinder_at(&tube, at, &bore, std::slice::from_ref(&rect), depth).is_err(), "{depth}");
        }
        assert!(emboss_cylinder_at(&tube, at, &bore, std::slice::from_ref(&rect), -1.9).is_ok());
        // The sketch's side of the tangent plane does not matter in a bore.
        let flipped = Plane::new(Vec3::Y * 8., Vec3::X, Vec3::Z).unwrap();
        assert!(infer_cylinder_emboss(&tube, &flipped, &[rect], 1.).unwrap().is_some());
    }

    /// #36613: a raised profile that ends exactly on an end face of the wall touches it and does
    /// not cross it, so it wraps like one that ends short of it, outside and in a bore, on a whole
    /// cylinder and on the wall of a cup: one valid shell, and the exact volume of the sector
    /// `|rr² - r²| / 2r` per area of the profile. One that runs past the end is refused by the end
    /// face, not the seam.
    #[test]
    fn a_raised_profile_that_ends_on_an_end_face_wraps() {
        let (cylinder, boolean) = (solidcraft_kernel::cylinder, solidcraft_kernel::boolean);
        let outer = cylinder(Vec3::ZERO, Vec3::Z, 11.5, 14.).unwrap();
        let cut = |from: f64| {
            let hole = cylinder(Vec3::Z * from, Vec3::Z, 10.5, 20.).unwrap();
            boolean(&outer, &hole, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap()
        };
        let (tube, cup) = (cut(-1.), cut(2.));
        let outside = Plane::new(-Vec3::Y * 11.5, Vec3::X, Vec3::Z).unwrap();
        let bore = Plane::new(-Vec3::Y * 10.5, Vec3::X, Vec3::Z).unwrap();
        // On the seam of the wall, and a wall standing on a flange, which its lower end touches.
        let seam = Plane::new(Vec3::X * 11.5, Vec3::Y, Vec3::Z).unwrap();
        let disc = cylinder(-Vec3::Z * 3., Vec3::Z, 15., 3.).unwrap();
        let flanged = boolean(&outer, &disc, solidcraft_kernel::BoolOp::Union).unwrap().unwrap();
        let rect = |w: f64, z0: f64, z1: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(-w, z0), Vec2::new(w, z0), Vec2::new(w, z1), Vec2::new(-w, z1)]),
            holes: vec![],
        };
        // The whole height, one end, the other; and, in the cup's bore, down to its floor.
        let cases = [
            (&tube, &outside, 11.5, 0., 14.),
            (&tube, &outside, 11.5, 0., 7.),
            (&tube, &outside, 11.5, 5., 14.),
            (&tube, &bore, 10.5, 0., 14.),
            (&tube, &seam, 11.5, 0., 14.),
            (&flanged, &outside, 11.5, 0., 14.),
            (&cup, &outside, 11.5, 0., 14.),
            (&cup, &bore, 10.5, 2., 14.),
        ];
        for (body, sketch, r, z0, z1) in cases {
            let region = rect(5., z0, z1);
            let rr: f64 = if r > 11. { r + 1. } else { r - 1. };
            let result = emboss_cylinder(body, sketch, std::slice::from_ref(&region), 1.).unwrap();
            assert_eq!(result.shell_count(), 1, "r {r} {z0}..{z1}");
            assert!(result.validity().is_empty(), "r {r} {z0}..{z1}: {:?}", result.validity());
            let want = region.area() * (rr * rr - r * r).abs() / (2. * r);
            let change = volume(&result) - volume(body);
            assert!((change - want).abs() < 1e-6 * region.area(), "r {r} {z0}..{z1}: {change} vs {want}");
        }
        // On a round end that planes tangent to it carry on, the profile on the round alone.
        let slab = round_ended(15.);
        let (from, reach) = (volume(&slab), emboss_cylinder(&slab, &on_round_end(), &[rect(5., -10., 10.)], 1.).unwrap());
        assert!(reach.shell_count() == 1 && reach.validity().is_empty());
        assert!((volume(&reach) - from - 200. * 21. / 20.).abs() < 1e-4, "{}", volume(&reach) - from);
        let e = emboss_cylinder(&slab, &on_round_end(), &[rect(17., -10., 10.)], 1.).unwrap_err().to_string();
        assert!(e.contains("planes tangent to it carry on"), "{e}");
        // Beside a profile that ends short of both ends, both are raised.
        let mut inside = rect(2., 4., 9.);
        inside.outer = Loop2::polygon(&inside.outer.segs.iter().map(|s| s.start() + Vec2::new(9., 0.)).collect::<Vec<_>>());
        let both = [rect(5., 0., 14.), inside];
        let result = emboss_cylinder(&tube, &outside, &both, 1.).unwrap();
        assert!(result.shell_count() == 1 && result.validity().is_empty());
        let want = (140. + 20.) * (12.5 * 12.5 - 11.5 * 11.5) / 23.;
        assert!((volume(&result) - volume(&tube) - want).abs() < 1e-4, "{}", volume(&result) - volume(&tube));
        let refused = |region: Region2| emboss_cylinder(&tube, &outside, &[region], 1.).unwrap_err().to_string();
        for (region, fix) in [(rect(5., 0., 15.), "make the profile shorter"), (rect(5., 8., 15.), "move the profile along the axis")] {
            let e = refused(region);
            assert!(e.contains("past an end face") && e.contains(fix) && !e.contains("seam"), "{e}");
        }
        let e = refused(rect(std::f64::consts::PI * 11.5, 0., 14.));
        assert!(e.contains("wraps a full turn cannot reach an end face"), "{e}");
    }

    /// Curved and slanted profiles wrapped on a full outside wall and in a bore: the body stays
    /// one valid shell and changes by the wrapped region's exact volume, the profile's area times
    /// `|rr² - r²| / 2r`; every fitted edge lies on its cylinder within the fit.
    /// Profiles a looser bound refused wrap (#19229 review): a long slant that barely turns round
    /// a thin wall needs few spans (only the way round bends the wrap), and a curve whose control
    /// points pass the top endcap while the curve stays short of it is clear of the endcap.
    #[test]
    fn long_slants_and_curves_near_an_endcap_wrap() {
        let thin = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 1., 200.).unwrap();
        let on_thin = Plane::new(Vec3::Y, -Vec3::X, Vec3::Z).unwrap();
        let slant = Loop2::polygon(&[Vec2::new(-0.25, 1.), Vec2::new(0.25, 1.), Vec2::new(0.45, 199.), Vec2::new(-0.05, 199.)]);
        // Endpoints at height 18, controls at 20: the curve peaks at 19.5 on a wall 20 high.
        let dome = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(2., 18.), b: Vec2::new(-2., 18.) },
                Seg2::Cubic { p0: Vec2::new(-2., 18.), p1: Vec2::new(-1., 20.), p2: Vec2::new(1., 20.), p3: Vec2::new(2., 18.) },
            ],
        };
        let outside = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10., 20.).unwrap();
        for (body, sketch, outer, r) in [(&thin, on_thin, slant, 1.), (&outside, plane(), dome, 10.)] {
            let region = Region2 { outer, holes: vec![] };
            let before = volume(body);
            for depth in [0.2, -0.2] {
                let rr: f64 = r + depth;
                let result = emboss_cylinder(body, &sketch, std::slice::from_ref(&region), depth).unwrap();
                assert_eq!(result.shell_count(), 1);
                assert!(result.validity().is_empty());
                let want = depth.signum() * region.area() * (rr * rr - r * r).abs() / (2. * r);
                let change = volume(&result) - before;
                assert!((change - want).abs() < 1e-6 * region.area(), "r {r} depth {depth}: {change} vs {want}");
            }
        }
        // A curve that does cross the endcap is still refused.
        let past = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(2., 18.), b: Vec2::new(-2., 18.) },
                Seg2::Cubic { p0: Vec2::new(-2., 18.), p1: Vec2::new(-1., 21.), p2: Vec2::new(1., 21.), p3: Vec2::new(2., 18.) },
            ],
        };
        let e = emboss_cylinder(&outside, &plane(), &[Region2 { outer: past, holes: vec![] }], 0.2).unwrap_err();
        assert!(e.to_string().contains("past an end face"), "{e}");
    }

    #[test]
    fn curved_and_slanted_profiles_wrap_to_the_analytic_volume() {
        let circle = |c: Vec2, r: f64| Loop2::circle(c, r);
        let quarter = std::f64::consts::FRAC_1_SQRT_2;
        // A circle of four conic quarters, a lens of two parabolic conics, a blob of cubics.
        let conics = |c: Vec2, r: f64| Loop2 {
            segs: [(1., 0., 1., 1., 0., 1.), (0., 1., -1., 1., -1., 0.), (-1., 0., -1., -1., 0., -1.), (0., -1., 1., -1., 1., 0.)]
                .iter()
                .map(|&(ax, ay, px, py, bx, by)| Seg2::Conic {
                    a: c + Vec2::new(ax, ay) * r,
                    apex: c + Vec2::new(px, py) * r,
                    b: c + Vec2::new(bx, by) * r,
                    w: quarter,
                })
                .collect(),
        };
        let lens = Loop2 {
            segs: vec![
                Seg2::Conic { a: Vec2::new(-2., 7.5), apex: Vec2::new(0., 5.), b: Vec2::new(2., 7.5), w: 1. },
                Seg2::Conic { a: Vec2::new(2., 7.5), apex: Vec2::new(0., 10.), b: Vec2::new(-2., 7.5), w: 1. },
            ],
        };
        let k = 0.552_284_75 * 2.;
        let blob = Loop2 {
            segs: vec![
                Seg2::Cubic { p0: Vec2::new(2., 7.5), p1: Vec2::new(2., 7.5 + k), p2: Vec2::new(k, 9.5), p3: Vec2::new(0., 9.5) },
                Seg2::Cubic { p0: Vec2::new(0., 9.5), p1: Vec2::new(-k, 9.5), p2: Vec2::new(-2.5, 7.5 + k), p3: Vec2::new(-2.5, 7.5) },
                Seg2::Cubic { p0: Vec2::new(-2.5, 7.5), p1: Vec2::new(-2.5, 7.5 - k), p2: Vec2::new(-k, 5.5), p3: Vec2::new(0., 5.5) },
                Seg2::Cubic { p0: Vec2::new(0., 5.5), p1: Vec2::new(k, 5.5), p2: Vec2::new(2., 7.5 - k), p3: Vec2::new(2., 7.5) },
            ],
        };
        let slanted = Loop2::polygon(&[Vec2::new(-2., 5.), Vec2::new(1., 5.), Vec2::new(2., 10.), Vec2::new(-1., 10.)]);
        let profiles = [
            Region2 { outer: circle(Vec2::new(0., 7.5), 2.), holes: vec![] },
            Region2 { outer: slanted, holes: vec![] },
            Region2 { outer: circle(Vec2::new(0., 10.), 3.), holes: vec![circle(Vec2::new(0., 10.), 1.)] },
            Region2 { outer: conics(Vec2::new(0., 10.), 2.5), holes: vec![] },
            Region2 { outer: lens, holes: vec![] },
            Region2 { outer: blob, holes: vec![] },
        ];
        let outside = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10., 20.).unwrap();
        let hole = solidcraft_kernel::cylinder(-Vec3::Z, Vec3::Z, 8., 22.).unwrap();
        let tube =
            solidcraft_kernel::boolean(&solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 12., 20.).unwrap(), &hole, solidcraft_kernel::BoolOp::Cut)
                .unwrap()
                .unwrap();
        let bore = Plane::new(Vec3::Y * 8., -Vec3::X, Vec3::Z).unwrap();
        for (body, sketch, r, inward) in [(&outside, plane(), 10., false), (&tube, bore, 8., true)] {
            let before = volume(body);
            for region in &profiles {
                let area = region.area();
                for depth in [1., -1.] {
                    let rr: f64 = if inward { r - depth } else { r + depth };
                    let result = emboss_cylinder(body, &sketch, std::slice::from_ref(region), depth).unwrap();
                    assert_eq!(result.shell_count(), 1);
                    assert!(result.validity().is_empty());
                    let want = depth.signum() * area * (rr * rr - r * r).abs() / (2. * r);
                    let change = volume(&result) - before;
                    assert!((change - want).abs() < 1e-6 * area, "{area} at {depth}: {change} vs {want}");
                    let rec = record(&result).unwrap();
                    let fit = rec.tolerance * 0.25;
                    for e in rec.edges.iter().filter(|e| matches!(e.curve, Curve::Spline { .. })) {
                        let c = solidcraft_kernel::services::brep::eval::CurveEval::new(&e.curve).unwrap();
                        let off = (0..=200)
                            .map(|i| c.point(i as f64 / 200.).unwrap())
                            .map(|p| ((p.x.det_hypot(p.y) - r).abs()).min((p.x.det_hypot(p.y) - rr).abs()))
                            .fold(0.0, f64::max);
                        assert!(off <= fit, "an edge {off} off its cylinder");
                    }
                }
            }
        }
        // Inference finds the wall for a circle, and anchors on the profile.
        let (_, at) = infer_cylinder_emboss(&outside, &plane(), &profiles[..1], 1.).unwrap().unwrap();
        assert!((at.x.det_hypot(at.y) - 10.).abs() < 1e-9);
        // A curve still may not cross the endcap, even where its ends do not.
        let over = Region2 { outer: circle(Vec2::new(0., 18.5), 2.), holes: vec![] };
        let e = emboss_cylinder(&outside, &plane(), &[over], 1.).unwrap_err();
        assert!(e.to_string().contains("past an end face"), "{e}");
    }

    /// A bore extruded with its tube (an annulus extruded, not a cylinder cut out) has its form's
    /// arcs along v and the axis along u. A curved profile on it is wrapped as on any bore, its
    /// pcurves on the face's own u and v; it was refused as "the wall's surface form is not one
    /// of equal circular arcs" (#16923). The body stays one valid shell and changes by the
    /// region's area times `|rr² - r²| / 2r`, raised towards the axis or sunk away from it.
    #[test]
    fn a_curved_profile_wraps_into_an_extruded_bore() {
        let ring = Region2 { outer: Loop2::circle(Vec2::ZERO, 10.), holes: vec![Loop2::circle(Vec2::ZERO, 8.)] };
        let tube = solidcraft_kernel::extrude(&Plane::XY, &[ring], 0., 20.).unwrap().remove(0);
        let bore = Plane::new(Vec3::Y * 8., -Vec3::X, Vec3::Z).unwrap();
        let profiles = [
            Region2 { outer: Loop2::circle(Vec2::new(0., 10.), 2.), holes: vec![] },
            Region2 { outer: Loop2::circle(Vec2::new(0., 10.), 3.), holes: vec![Loop2::circle(Vec2::new(0., 10.), 1.)] },
        ];
        let before = volume(&tube);
        for region in &profiles {
            let area = region.area();
            for depth in [1., -1.] {
                let rr: f64 = 8. - depth;
                let result = emboss_cylinder(&tube, &bore, std::slice::from_ref(region), depth).unwrap();
                assert_eq!(result.shell_count(), 1);
                assert!(result.validity().is_empty());
                let want = depth.signum() * area * (rr * rr - 64.).abs() / 16.;
                let change = volume(&result) - before;
                assert!((change - want).abs() < 1e-6 * area, "{area} at {depth}: {change} vs {want}");
            }
        }
    }

    /// Two curved profiles whose chords cross without the curves meeting are wrapped; two
    /// circles that overlap are refused.
    #[test]
    fn wrapped_curves_are_checked_as_curves_not_chords() {
        let body = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10., 20.).unwrap();
        let apart = [
            Region2 { outer: Loop2::circle(Vec2::new(-2., 8.), 1.5), holes: vec![] },
            Region2 { outer: Loop2::circle(Vec2::new(2., 8.), 1.5), holes: vec![] },
        ];
        assert!(emboss_cylinder(&body, &plane(), &apart, 1.).is_ok());
        let overlapping = [
            Region2 { outer: Loop2::circle(Vec2::new(-1., 8.), 1.5), holes: vec![] },
            Region2 { outer: Loop2::circle(Vec2::new(1., 8.), 1.5), holes: vec![] },
        ];
        assert!(emboss_cylinder(&body, &plane(), &overlapping, 1.).is_err());
    }

    /// A fitted wrap survives the boolean after it, on small and large walls, shallow and deep: a
    /// box cut through half of a wrapped circle leaves half the body and half the wrap, and a pin
    /// joined across the circle leaves one valid shell.
    #[test]
    fn a_fitted_wrap_takes_a_boolean_after_it() {
        let circle = Region2 { outer: Loop2::circle(Vec2::new(0., 10.), 2.5), holes: vec![] };
        for r in [4., 10., 100.] {
            let body = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, r, 20.).unwrap();
            let sketch = Plane::new(Vec3::Y * r, -Vec3::X, Vec3::Z).unwrap();
            for depth in [0.2, 2., -0.2, -2.] {
                let wrapped = emboss_cylinder(&body, &sketch, std::slice::from_ref(&circle), depth).unwrap();
                let v = volume(&wrapped);
                let top = solidcraft_kernel::box_solid(Vec3::new(-2. * r, -2. * r, 10.), Vec3::new(2. * r, 2. * r, 30.)).unwrap();
                let cut = solidcraft_kernel::boolean(&wrapped, &top, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
                assert_eq!(cut.shell_count(), 1);
                assert!(cut.validity().is_empty());
                let want = 0.5 * v;
                assert!((volume(&cut) - want).abs() < 1e-6 * v, "{r} {depth}: {} vs {want}", volume(&cut));
                let pin = solidcraft_kernel::cylinder(Vec3::new(0., 0., 10.), Vec3::Y, 1., r + 4.).unwrap();
                let joined = solidcraft_kernel::boolean(&wrapped, &pin, solidcraft_kernel::BoolOp::Union).unwrap().unwrap();
                assert_eq!(joined.shell_count(), 1, "{r} {depth}");
                assert!(joined.validity().is_empty(), "{r} {depth}");
            }
        }
    }

    /// A wall bounded somewhere by a curve the wrap cannot follow (another cylinder's cut, a
    /// round's edge) is still wrapped where the profile is clear of it (#29571), changing by the
    /// region's exact volume, `area (rr^2 - r^2) / 2r`; a raised profile that reaches such a curve is
    /// still refused, a sunk one takes what is there beside it (#15516).
    #[test]
    fn a_curved_cut_away_from_the_profile_does_not_refuse_the_wrap() {
        let post = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 20., 60.).unwrap();
        // A cross hole of radius 5 along x at height 45: its edges on the wall are splines.
        let cross = solidcraft_kernel::cylinder(Vec3::new(-30., 0., 45.), Vec3::X, 5., 60.).unwrap();
        let drilled = solidcraft_kernel::boolean(&post, &cross, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        // A slanted top, its edge on the wall rounded: the round meets the wall in a NURBS curve.
        let up = Vec3::new(1., 0., 0.2).normalized().unwrap();
        let slant = Plane::new(Vec3::new(0., 0., 30.), up, Vec3::Y).unwrap();
        let above = Region2 {
            outer: Loop2::polygon(&[Vec2::new(-40., -40.), Vec2::new(40., -40.), Vec2::new(40., 40.), Vec2::new(-40., 40.)]),
            holes: vec![],
        };
        let cutter = solidcraft_kernel::extrude(&slant, &[above], 0., 40.).unwrap().remove(0);
        let short = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 20., 40.).unwrap();
        let cut = solidcraft_kernel::boolean(&short, &cutter, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        let rounded = solidcraft_kernel::fillet(&cut, &[Vec3::new(0., -20., 30.)], 0.5).unwrap();
        let (r, area) = (20., 25. * std::f64::consts::PI);
        let low = Plane::new(Vec3::new(0., -20., 15.), Vec3::X, Vec3::Z).unwrap();
        let disc = |c: Vec2, radius: f64| Region2 { outer: Loop2::circle(c, radius), holes: vec![] };
        for (body, depth, region) in [
            (&drilled, -1., disc(Vec2::ZERO, 5.)),
            (&drilled, 1., disc(Vec2::ZERO, 5.)),
            (&rounded, -0.2, disc(Vec2::ZERO, 5.)),
            (&rounded, 0.2, disc(Vec2::ZERO, 5.)),
        ] {
            let rr: f64 = r + depth;
            let result = emboss_cylinder(body, &low, std::slice::from_ref(&region), depth).unwrap();
            assert_eq!(result.shell_count(), 1);
            assert!(result.validity().is_empty());
            let want = depth.signum() * area * (rr * rr - r * r).abs() / (2. * r);
            let change = volume(&result) - volume(body);
            assert!((change - want).abs() < 1e-6 * area, "depth {depth}: {change} vs {want}");
        }
        // A disc across the hole's rim, or round the whole of it, is refused raised: on the side the
        // hole comes out of, across its lower edge (the hole's lowest point there is at height 40)
        // and round it; and from the sketch a quarter turn away, across its top. Sunk by 1, it takes
        // the slice under it less what the hole already took, `disc`'s middle `up` above the hole's.
        let taken = |up: f64, radius: f64| {
            let (rounds, turns) = (40, 20_000);
            let (dr, dt) = (1. / f64::from(rounds), 2. * radius / r / f64::from(turns));
            let half = |radius: f64, across: f64| (radius * radius - across * across).max(0.).sqrt();
            let mut sum = 0.;
            for i in 0..rounds {
                let rho = r - 1. + (f64::from(i) + 0.5) * dr;
                for j in 0..turns {
                    let t = (f64::from(j) + 0.5) * dt - radius / r;
                    let (label, hole) = (half(radius, r * t), half(5., rho * t.det_sin()));
                    let gone = ((up + label).min(hole) - (up - label).max(-hole)).max(0.);
                    sum += rho * (2. * label - gone);
                }
            }
            sum * dr * dt
        };
        let side = Plane::new(Vec3::new(-20., 0., 45.), -Vec3::Y, Vec3::Z).unwrap();
        for (plane, c, up, radius) in
            [(&side, Vec2::new(0., -5.5), -5.5, 1.), (&side, Vec2::ZERO, 0., 7.5), (&low, Vec2::new(-std::f64::consts::FRAC_PI_2 * r, 37.), 7., 3.)]
        {
            let e = emboss_cylinder(&drilled, plane, &[disc(c, radius)], 1.).unwrap_err();
            assert!(e.to_string().contains("curved cut"), "{c:?} r{radius}: {e}");
            let sunk = emboss_cylinder(&drilled, plane, &[disc(c, radius)], -1.).unwrap();
            assert!(sunk.validity().is_empty(), "{c:?} r{radius}");
            let (want, change) = (taken(up, radius), volume(&drilled) - volume(&sunk));
            assert!((change - want).abs() < 2e-5 * want, "{c:?} r{radius}: took {change}, not {want}");
        }
    }

    /// A profile that ends exactly on an end face of a wall with a cut elsewhere in it builds, as
    /// on a wall without the cut: a tube of radius R = 51.261…, 45 tall, with a cross hole, a
    /// window or a notch in its wall, and a label 20 round the wall by 18 along it. The label
    /// covers the angle 20 / R, so it changes the body by the slice of a ring between R and
    /// R ± 1 over that angle and height, 20 · 18 · |(R ± 1)² - R²| / 2R: 363.5114 raised and
    /// 356.4886 sunk. A profile that also meets the cut, holds it, runs past the end or sinks
    /// through the wall is still refused.
    #[test]
    fn a_profile_ends_on_an_end_face_of_a_wall_with_a_cut_in_it() {
        let (boolean, cut) = (solidcraft_kernel::boolean, solidcraft_kernel::BoolOp::Cut);
        let r = 51.261_049_394_710_895;
        // Extruded from its ring, from z = 5 to z = 50, as a sketched tube is.
        let ring = Region2 { outer: Loop2::circle(Vec2::ZERO, r), holes: vec![Loop2::circle(Vec2::ZERO, 46.25)] };
        let tube = solidcraft_kernel::extrude(&Plane::new(Vec3::Z * 5., Vec3::X, Vec3::Y).unwrap(), &[ring], 0., 45.).unwrap().remove(0);
        // A cross hole of radius 10 through both sides, about a line along y at height 20.
        let drill = solidcraft_kernel::cylinder(Vec3::new(0.5715, -66., 20.), Vec3::Y, 10., 132.).unwrap();
        let holed = boolean(&tube, &drill, cut).unwrap().unwrap();
        // The same from cylinder primitives.
        let turned = boolean(
            &solidcraft_kernel::cylinder(Vec3::Z * 5., Vec3::Z, r, 45.).unwrap(),
            &solidcraft_kernel::cylinder(Vec3::Z * 4., Vec3::Z, 46.25, 47.).unwrap(),
            cut,
        );
        let turned = boolean(&turned.unwrap().unwrap(), &drill, cut).unwrap().unwrap();
        // A window with straight edges, 10 wide from height 20 to 30; a notch as wide, down
        // from the top.
        let without = |lo: Vec3, hi: Vec3| boolean(&tube, &solidcraft_kernel::box_solid(lo, hi).unwrap(), cut).unwrap().unwrap();
        let window = without(Vec3::new(-5., -60., 20.), Vec3::new(5., -40., 30.));
        let notched = without(Vec3::new(-5., -60., 40.), Vec3::new(5., -40., 60.));
        // The sketch touches the wall along the line x = 0, y = -R: its x runs round the wall
        // and its y is the height.
        let sketch = Plane::new(Vec3::new(0., -r, 0.), Vec3::X, Vec3::Z).unwrap();
        let rect = |x0: f64, x1: f64, y0: f64, y1: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]),
            holes: vec![],
        };
        let slice = |area: f64, depth: f64| depth.signum() * area * ((r + depth) * (r + depth) - r * r).abs() / (2. * r);
        assert!((slice(360., 1.) - 363.511_438_063).abs() < 1e-8 && (slice(360., -1.) + 356.488_561_937).abs() < 1e-8);
        let built = |body: &Body, regions: &[Region2], depth: f64, case: &str| {
            let result = emboss_cylinder(body, &sketch, regions, depth).unwrap_or_else(|e| panic!("{case}, depth {depth}: {e}"));
            assert_eq!(result.shell_count(), 1, "{case}, depth {depth}");
            assert!(result.validity().is_empty(), "{case}, depth {depth}: {:?}", result.validity());
            let (area, change) = (regions.iter().map(Region2::area).sum::<f64>(), volume(&result) - volume(body));
            assert!((change - slice(area, depth)).abs() < 1e-6 * area, "{case}, depth {depth}: {change} vs {}", slice(area, depth));
        };
        let refused = |body: &Body, region: Region2, depth: f64| emboss_cylinder(body, &sketch, &[region], depth).unwrap_err().to_string();
        let crosses = CROSSES_AN_EDGE;
        for depth in [1., -1.] {
            // As before: on the tube without a cut, to its top and to its bottom; on the walls
            // with a cut, short of the end.
            built(&tube, &[rect(15., 35., 32., 50.)], depth, "the tube, to its top");
            built(&tube, &[rect(15., 35., 5., 23.)], depth, "the tube, to its bottom");
            for (body, case) in [(&holed, "a hole"), (&window, "a window"), (&notched, "a notch")] {
                built(body, &[rect(15., 35., 32., 49.)], depth, &format!("{case}, short of the top"));
            }
            // Now also to the end: the top and the bottom, beside the cut and far round from it,
            // and beside a profile that ends short of the end.
            for (body, case) in [(&holed, "a hole"), (&turned, "a hole in a primitive"), (&window, "a window"), (&notched, "a notch")] {
                built(body, &[rect(15., 35., 32., 50.)], depth, &format!("{case}, to the top"));
                built(body, &[rect(15., 35., 5., 23.)], depth, &format!("{case}, to the bottom"));
            }
            built(&holed, &[rect(11., 31., 32., 50.)], depth, "a hole, to the top beside it");
            built(&holed, &[rect(40., 60., 5., 50.)], depth, "a hole, from end to end far from it");
            built(&holed, &[rect(15., 35., 32., 50.), rect(40., 50., 10., 20.)], depth, "a hole, one of two to the top");
            // Still refused. Past the end, raised or sunk: the profile crosses the end's edge.
            for body in [&holed, &window, &notched] {
                assert!(refused(body, rect(15., 35., 32., 52.), depth).contains(crosses), "past the top, depth {depth}");
            }
            // A sunk one takes nothing where the cut is, and builds
            // (`a_sunk_profile_runs_over_a_cut_in_the_wall`).
            if depth < 0. {
                continue;
            }
            // To the end and across the cut, or with the cut inside it.
            let e = refused(&holed, rect(0., 20., 25., 50.), depth);
            assert!(e.contains(REACHES_CURVED_CUT), "across the hole, depth {depth}: {e}");
            let e = refused(&holed, rect(-15., 15., 5., 50.), depth);
            assert!(e.contains(REACHES_CURVED_CUT), "round the hole, depth {depth}: {e}");
            let e = refused(&window, rect(0., 20., 25., 50.), depth);
            assert!(e.contains(crosses), "across the window, depth {depth}: {e}");
            let e = refused(&window, rect(-15., 15., 15., 50.), depth);
            assert!(e.contains(CUT_INSIDE_AT_END), "round the window, depth {depth}: {e}");
            // So with the cut inside one profile, short of the end, and another to the end: every
            // profile is then swept whole, and a raised one would cover the window.
            let mut two = [rect(-15., 15., 15., 45.), rect(20., 40., 32., 50.)];
            for order in ["first", "last"] {
                let e = emboss_cylinder(&window, &sketch, &two, depth)
                    .map_or_else(|e| e.to_string(), |b| format!("built {}", volume(&b) - volume(&window)));
                assert!(e.contains(CUT_INSIDE_AT_END), "the one round the window {order}, depth {depth}: {e}");
                two.reverse();
            }
            // Across the mouth of the notch, and round the notch: the profile meets its sides.
            for low in [45., 35.] {
                let e = refused(&notched, rect(-15., 15., low, 50.), depth);
                assert!(e.contains(crosses), "the notch from {low}, depth {depth}: {e}");
            }
        }
        // The wall is 5.011 thick: a profile sunk 6 breaks through it at the end as short of it.
        for top in [49., 50.] {
            let e = refused(&holed, rect(15., 35., 32., top), -6.);
            assert!(e.contains("the sunk profile breaks through another face of the body"), "sunk 6 to {top}: {e}");
            built(&holed, &[rect(15., 35., 32., top)], 6., "a hole, raised 6");
        }
        // With no face picked, the point that names the wall is a point of the profile between
        // the wall's ends, though the profile's first edge lies along the bottom end.
        let label = rect(15., 35., 5., 23.);
        let (face, at) = infer_cylinder_emboss(&holed, &sketch, std::slice::from_ref(&label), -1.).unwrap().unwrap();
        assert!(matches!(face_surf(&holed, face), Some(Surf::Cylinder { r: radius, .. }) if (radius - r).abs() < 1e-9));
        let side = Vec3::new(r * (35. / r).det_sin(), -r * (35. / r).det_cos(), 14.);
        assert!(at.dist(side) < 1e-9, "{at:?} vs {side:?}");
        let result = emboss_cylinder_at(&holed, at, &sketch, std::slice::from_ref(&label), -1.).unwrap();
        assert!((volume(&result) - volume(&holed) - slice(360., -1.)).abs() < 1e-6 * 360.);
    }

    /// A sunk profile may run over a cut in the wall (#15516): it takes what is there and nothing
    /// where the cut is. On the tube of the test above, with its cross hole, its window or its notch,
    /// a label is sunk across the cut's edge, round the whole cut, to an end face too, through the
    /// wall, and from the bore. What each takes is worked out from the drawing alone: the slice of
    /// the ring between the two radii, its height at each angle less the part in the cut, added up
    /// over the angle and the radius. Still refused: raised, past the end, wholly in the cut, under
    /// a boss, and through the wall where the label only comes near the cut.
    #[test]
    fn a_sunk_profile_runs_over_a_cut_in_the_wall() {
        let (boolean, cut) = (solidcraft_kernel::boolean, solidcraft_kernel::BoolOp::Cut);
        let (r, bore) = (51.261_049_394_710_895, 46.25);
        let ring = Region2 { outer: Loop2::circle(Vec2::ZERO, r), holes: vec![Loop2::circle(Vec2::ZERO, bore)] };
        let tube = solidcraft_kernel::extrude(&Plane::new(Vec3::Z * 5., Vec3::X, Vec3::Y).unwrap(), &[ring], 0., 45.).unwrap().remove(0);
        let drill = solidcraft_kernel::cylinder(Vec3::new(0.5715, -66., 20.), Vec3::Y, 10., 132.).unwrap();
        let without = |lo: Vec3, hi: Vec3| boolean(&tube, &solidcraft_kernel::box_solid(lo, hi).unwrap(), cut).unwrap().unwrap();
        let holed = boolean(&tube, &drill, cut).unwrap().unwrap();
        let window = without(Vec3::new(-5., -60., 20.), Vec3::new(5., -40., 30.));
        let notched = without(Vec3::new(-5., -60., 40.), Vec3::new(5., -40., 60.));
        let on = |radius: f64| Plane::new(Vec3::new(0., -radius, 0.), Vec3::X, Vec3::Z).unwrap();
        let rect = |x0: f64, x1: f64, y0: f64, y1: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]),
            holes: vec![],
        };
        // The heights each cut takes of the line at `x` across the tube, if any.
        let hole = |x: f64| {
            let half = 100. - (x - 0.5715) * (x - 0.5715);
            (half > 0.).then(|| (20. - half.sqrt(), 20. + half.sqrt()))
        };
        let square = |x: f64| (x.abs() < 5.).then_some((20., 30.));
        let notch = |x: f64| (x.abs() < 5.).then_some((40., 60.));
        // What a label on the wall of radius `on`, from `x0` to `x1` round it and `y0` to `y1` along
        // it, takes between the radii `from` and `to`.
        type Heights<'a> = &'a dyn Fn(f64) -> Option<(f64, f64)>;
        let taken = |[x0, x1, y0, y1]: [f64; 4], on: f64, (from, to): (f64, f64), cut: Heights| {
            let (rounds, turns) = (40, 20_000);
            let (dr, dt) = ((to - from) / f64::from(rounds), (x1 - x0) / on / f64::from(turns));
            let mut sum = 0.;
            for i in 0..rounds {
                let rho = from + (f64::from(i) + 0.5) * dr;
                for j in 0..turns {
                    let t = x0 / on + (f64::from(j) + 0.5) * dt;
                    let gone = cut(rho * t.det_sin()).map_or(0., |(lo, hi)| (hi.min(y1) - lo.max(y0)).max(0.));
                    sum += rho * (y1 - y0 - gone);
                }
            }
            sum * dr * dt
        };
        // (the sum itself, where there is no cut: 360 of the wall, 1 deep)
        assert!((taken([15., 35., 32., 50.], r, (r - 1., r), &|_| None) - 356.488_561_937).abs() < 1e-6);
        let built = |body: &Body, outside: bool, label: [f64; 4], depth: f64, cut: Heights, case: &str| {
            let [x0, x1, y0, y1] = label;
            let wall = if outside { r } else { bore };
            let result = emboss_cylinder(body, &on(wall), &[rect(x0, x1, y0, y1)], depth).unwrap_or_else(|e| panic!("{case}, {depth}: {e}"));
            assert!(result.validity().is_empty(), "{case}, {depth}: {:?}", result.validity());
            let radii = if outside { ((r + depth).max(bore), r) } else { (bore, (bore - depth).min(r)) };
            let (want, change) = (taken(label, wall, radii, cut), volume(body) - volume(&result));
            assert!((change - want).abs() < 2e-5 * want, "{case}, {depth}: took {change}, not {want}");
        };
        let cuts: [(&Body, Heights, &str); 3] = [(&holed, &hole, "a hole"), (&window, &square, "a window"), (&notched, &notch, "a notch")];
        for (body, cut, case) in cuts {
            for (label, place) in [
                ([0., 20., 25., 45.], "across its edge"),
                ([0., 20., 25., 50.], "across its edge to the top"),
                ([-20., 3., 5., 45.], "across its edge from the bottom"),
                ([-15., 15., 7., 47.], "round it"),
                ([-15., 15., 5., 50.], "round it from end to end"),
            ] {
                // Into the wall, and through it, which is 5.011 thick.
                for depth in [-1., -20.] {
                    built(body, true, label, depth, cut, &format!("{case}, {place}"));
                }
            }
            built(body, false, [0., 20., 25., 50.], -1., cut, &format!("{case}, from the bore"));
        }
        // A vent through one side of a sleeve made of two cylinders: the cut moves the wall's seam to
        // the vent's own rim, 3.7 beside its middle and up from there, and a label across it crosses both.
        let pipe = |radius: f64, z: f64, h: f64| solidcraft_kernel::cylinder(Vec3::Z * z, Vec3::Z, radius, h).unwrap();
        let sleeve = boolean(&pipe(30., 0., 64.), &pipe(26., -1., 66.), cut).unwrap().unwrap();
        let sleeve = solidcraft_kernel::transform(&sleeve, Vec3::ZERO, Vec3::ZERO, Vec3::Z, -118_f64.to_radians()).unwrap();
        let vent = solidcraft_kernel::cylinder(Vec3::Z * 33.5, -Vec3::Y, 4., 35.).unwrap();
        let vented = boolean(&sleeve, &vent, cut).unwrap().unwrap();
        let round_vent = |x: f64| {
            let half = 16. - x * x;
            (half > 0.).then(|| (33.5 - half.sqrt(), 33.5 + half.sqrt()))
        };
        for label in [[2., 8., 30., 44.], [3., 6., 31., 42.], [-6., 6., 28., 46.], [-9., 3.9, 34., 50.]] {
            for (depth, inner) in [(-1., 29.), (-8., 26.)] {
                let [x0, x1, y0, y1] = label;
                let result = emboss_cylinder(&vented, &on(30.), &[rect(x0, x1, y0, y1)], depth).unwrap_or_else(|e| panic!("{label:?}, {depth}: {e}"));
                assert!(result.validity().is_empty(), "{label:?}, {depth}: {:?}", result.validity());
                let (want, change) = (taken(label, 30., (inner, 30.), &round_vent), volume(&vented) - volume(&result));
                assert!((change - want).abs() < 2e-5 * want, "{label:?}, {depth}: took {change}, not {want}");
            }
        }
        // Beside the hole in the corner of the box round its rim, clear of the rim itself (12.3
        // from the hole's middle): a label as on any wall, so it may not go through.
        let near = [9.5, 28.5, 28.5, 40.];
        built(&holed, true, near, -1., &|_| None, "near the hole");
        let sketch = on(r);
        let refused = |body: &Body, [x0, x1, y0, y1]: [f64; 4], depth: f64| {
            emboss_cylinder(body, &sketch, &[rect(x0, x1, y0, y1)], depth)
                .map_or_else(|e| e.to_string(), |b| format!("took {}", volume(body) - volume(&b)))
        };
        let e = refused(&holed, near, -6.);
        assert!(e.contains("the sunk profile breaks through another face of the body"), "{e}");
        // It may leave a thin wall (0.111), but not one the hole's side has come through: that runs
        // nearer to the label the deeper it is, 10.2 from the hole's middle on the wall, 9.6 at the floor.
        built(&holed, true, near, -4.9, &|_| None, "near the hole");
        let nearer = [8., 27., 27., 40.];
        built(&holed, true, nearer, -1., &|_| None, "nearer to the hole");
        let e = refused(&holed, nearer, -4.9);
        assert!(e.contains("the sunk profile breaks through another face of the body"), "{e}");
        // A wall of half a turn that planes carry on, with a hole 2 in radius in its middle: a label
        // on the wall, clear of the hole or over it, takes what is there. One that runs on to the
        // plane is refused, as any is where the wall has a cut in it.
        let drill = solidcraft_kernel::cylinder(Vec3::new(-20., 0., 10.), Vec3::X, 2., 15.).unwrap();
        let slot = boolean(&round_ended(15.), &drill, cut).unwrap().unwrap();
        let round = |x: f64| (x.abs() < 2.).then(|| (-(4. - x * x).sqrt(), (4. - x * x).sqrt()));
        let none = |_: f64| None;
        for (label, cut) in [([1.9, 9., 1.9, 5.], &none as Heights), ([-1., 9., -3., 3.], &round), ([-9., 9., -3., 3.], &round)] {
            let [x0, x1, y0, y1] = label;
            let result = emboss_cylinder(&slot, &on_round_end(), &[rect(x0, x1, y0, y1)], -0.5).unwrap_or_else(|e| panic!("{label:?}: {e}"));
            assert!(result.validity().is_empty(), "{label:?}");
            let (want, change) = (taken(label, 10., (9.5, 10.), cut), volume(&slot) - volume(&result));
            assert!((change - want).abs() < 2e-5 * want, "{label:?}: took {change}, not {want}");
        }
        for [x0, x1, y0, y1] in [[12., 20., -3., 3.], [-1., 20., -3., 3.], [1.9, 20., 1.9, 5.], [-1., 5. * std::f64::consts::PI, -3., 3.]] {
            for depth in [-0.5, 0.5] {
                let e = emboss_cylinder(&slot, &on_round_end(), &[rect(x0, x1, y0, y1)], depth).map(|_| ()).unwrap_err().to_string();
                assert!(
                    e.contains("profile crosses an edge of the cylindrical face") || (x0 < 0. && e.contains(REACHES_CURVED_CUT)),
                    "{x0} to {x1}, {depth}: {e}"
                );
            }
        }
        let e = refused(&holed, [-2., 2., 18., 22.], -1.);
        assert!(e.contains("sketch must be tangent to one cylindrical wall"), "in the hole: {e}");
        let e = refused(&holed, [0., 20., 25., 45.], 1.);
        assert!(e.contains(REACHES_CURVED_CUT), "raised: {e}");
        // Past the end through the notch, where no edge of the wall is met: refused like one beside
        // it, as one rectangle and with its sides split at a height in the notch. So is one round
        // the whole notch.
        for (label, place) in [([-2., 2., 35., 55.], "in the notch"), ([-15., 15., 35., 55.], "round it"), ([15., 30., 35., 55.], "beside it")] {
            let e = refused(&notched, label, -1.);
            assert!(e.contains(CROSSES_AN_EDGE), "past the end, {place}: {e}");
            let [x0, x1, y0, y1] = label;
            let corners = [(x0, y0), (x1, y0), (x1, 45.), (x1, y1), (x0, y1), (x0, 45.)].map(|(x, y)| Vec2::new(x, y));
            let split = Region2 { outer: Loop2::polygon(&corners), holes: vec![] };
            let e = emboss_cylinder(&notched, &sketch, std::slice::from_ref(&split), -1.).map(|_| ()).unwrap_err().to_string();
            assert!(e.contains(CROSSES_AN_EDGE), "past the end with split sides, {place}: {e}");
        }
        // Up to the end, with the same split sides, it takes what is under the notch.
        let corners = [(-2., 35.), (2., 35.), (2., 45.), (2., 50.), (-2., 50.), (-2., 45.)].map(|(x, y)| Vec2::new(x, y));
        let split = Region2 { outer: Loop2::polygon(&corners), holes: vec![] };
        let result = emboss_cylinder(&notched, &sketch, &[split], -1.).unwrap();
        let (want, change) = (taken([-2., 2., 35., 50.], r, (r - 1., r), &notch), volume(&notched) - volume(&result));
        assert!((change - want).abs() < 2e-5 * want, "to the end with split sides: took {change}, not {want}");
        // A boss on the wall: sunk over its foot, the label would hollow it out from below.
        let peg = solidcraft_kernel::cylinder(Vec3::new(0., -48., 20.), Vec3::new(0., -1., 0.), 6., 20.).unwrap();
        let bossed = boolean(&tube, &peg, solidcraft_kernel::BoolOp::Union).unwrap().unwrap();
        for label in [[0., 20., 22., 45.], [-15., 15., 8., 45.]] {
            let e = refused(&bossed, label, -1.);
            assert!(e.contains(UNDER_A_BOSS), "{label:?}: {e}");
        }
        // Two labels, one over the hole and one beside it, and one with a hole of its own round the
        // cut: each takes its own part.
        let (over, beside) = ([0., 20., 25., 45.], [30., 40., 10., 20.]);
        let two = [rect(0., 20., 25., 45.), rect(30., 40., 10., 20.)];
        let result = emboss_cylinder(&holed, &sketch, &two, -1.).unwrap();
        let want = taken(over, r, (r - 1., r), &hole) + taken(beside, r, (r - 1., r), &|_| None);
        assert!((volume(&holed) - volume(&result) - want).abs() < 2e-5 * want, "two labels");
        let framed = Region2 { outer: rect(-20., 20., 6., 45.).outer, holes: vec![rect(-5., 5., 15., 25.).outer] };
        let result = emboss_cylinder(&holed, &sketch, &[framed], -1.).unwrap();
        // (the label's own hole lies in the drilled one)
        let want = taken([-20., 20., 6., 45.], r, (r - 1., r), &hole);
        assert!((volume(&holed) - volume(&result) - want).abs() < 2e-5 * want, "a label with a hole");
        // A label whose first side runs along the window's upper edge: the point that names the wall
        // is not on that edge, where the window's own face would do as well.
        for (x0, x1) in [(-4., 4.), (-4., 20.), (-20., 20.)] {
            let label = rect(x0, x1, 30., 45.);
            let (_, at) = infer_cylinder_emboss(&window, &sketch, std::slice::from_ref(&label), -1.).unwrap().unwrap();
            assert!((at.z - 30.).abs() > 0.009 || at.x.abs() > 5.009, "{x0} to {x1}: {at:?}");
            let result = emboss_cylinder_at(&window, at, &sketch, std::slice::from_ref(&label), -1.).unwrap();
            let want = taken([x0, x1, 30., 45.], r, (r - 1., r), &|_| None);
            assert!((volume(&window) - volume(&result) - want).abs() < 2e-5 * want, "{x0} to {x1}, above the window");
        }
        // With no face picked, the point that names the wall is on the wall, not in the hole, though
        // the middle of the label's first edge is in it.
        let label = rect(-14., 20., 20., 45.);
        let (_, at) = infer_cylinder_emboss(&holed, &sketch, std::slice::from_ref(&label), -1.).unwrap().unwrap();
        assert!(((at.x - 0.5715) * (at.x - 0.5715) + (at.z - 20.) * (at.z - 20.)).sqrt() > 10.1, "{at:?}");
        let result = emboss_cylinder_at(&holed, at, &sketch, std::slice::from_ref(&label), -1.).unwrap();
        let want = taken([-14., 20., 20., 45.], r, (r - 1., r), &hole);
        assert!((volume(&holed) - volume(&result) - want).abs() < 2e-5 * want, "no face picked");
        // So it is where the cut, a window wider than the label, leaves only a strip of the wall
        // under it, 1 or 0.05 high, from the end to the window.
        for strip in [1., 0.05] {
            let windowed = without(Vec3::new(-10., -60., 5. + strip), Vec3::new(10., -40., 30.));
            let label = rect(-4., 4., 5., 25.);
            let (_, at) = infer_cylinder_emboss(&windowed, &sketch, std::slice::from_ref(&label), -1.).unwrap().unwrap();
            assert!(at.z > 5. && at.z < 5. + strip, "{strip}: {at:?}");
            let result = emboss_cylinder_at(&windowed, at, &sketch, std::slice::from_ref(&label), -1.).unwrap();
            let want = taken([-4., 4., 5., 25.], r, (r - 1., r), &|_| Some((5. + strip, 30.)));
            let change = volume(&windowed) - volume(&result);
            assert!((change - want).abs() < 2e-5 * want + 1e-7, "a strip of {strip}: took {change}, not {want}");
        }
        // A disc whose middle and whose drawn start both lie in the window still finds the wall its
        // top runs over: it takes the part of it over the window, a segment 2 high of a radius of 4.
        let windowed = without(Vec3::new(-10., -60., 20.), Vec3::new(10., -40., 30.));
        let disc = Region2 { outer: Loop2::circle(Vec2::new(0., 28.), 4.), holes: vec![] };
        let result = emboss_cylinder(&windowed, &sketch, &[disc], -1.).unwrap();
        let segment = 16. * std::f64::consts::FRAC_PI_3 - 2. * 12_f64.sqrt();
        let (want, change) = (segment * (r - 0.5) / r, volume(&windowed) - volume(&result));
        assert!((change - want).abs() < 2e-5 * want, "a disc over the window's edge: took {change}, not {want}");
        // A label wholly in a pocket 2.26 deep lies on no wall, however deep it goes, though its top
        // runs along the pocket's own edge and another label lies on the wall.
        let pocket = without(Vec3::new(-5., -60., 20.), Vec3::new(5., -49., 30.));
        for depth in [-0.5, -3.] {
            let labels = [rect(15., 30., 32., 45.), rect(-2., 2., 22., 30.)];
            let e = emboss_cylinder(&pocket, &sketch, &labels, depth).map(|_| ()).unwrap_err().to_string();
            assert!(e.contains(NOT_ON_FACE), "in a pocket, {depth}: {e}");
        }
        // So does one in a pocket whose floor lies only 0.005 or 0.02 under the wall, while one that
        // is partly on the wall runs over that pocket and takes its floor with it.
        for deep in [0.005, 0.02] {
            let shallow = without(Vec3::new(-1., -60., 20.), Vec3::new(1., deep - r, 30.));
            let beside = rect(15., 30., 32., 45.);
            let e = emboss_cylinder(&shallow, &sketch, &[beside.clone(), rect(-0.1, 0.1, 22., 30.)], -0.5).map(|_| ()).unwrap_err().to_string();
            assert!(e.contains(NOT_ON_FACE), "in a pocket {deep} deep: {e}");
            let result = emboss_cylinder(&shallow, &sketch, &[beside, rect(-0.1, 0.1, 22., 31.)], -0.5).unwrap();
            let whole = taken([15., 30., 32., 45.], r, (r - 0.5, r), &|_| None) + taken([-0.1, 0.1, 22., 31.], r, (r - 0.5, r), &|_| None);
            let change = volume(&shallow) - volume(&result);
            // the pocket had taken at most 0.02 of the 0.2 by 8 under its rim
            assert!(change < whole && change > whole - 0.2 * 8. * 0.021, "over a pocket {deep} deep: {change} of {whole}");
        }
    }

    /// A wall face of any body is wrapped, bounded by that face (#12029): a half tube, the
    /// rounded corner of a box, the wall of a revolved part under its flange. Each changes by the
    /// wrapped region's exact volume and stays one valid shell. Material raised into another part
    /// of the body, or sunk through another face, is refused, and the saved pick chooses between
    /// two walls of one radius.
    #[test]
    fn a_wall_face_of_any_body_is_wrapped() {
        let tube = solidcraft_kernel::boolean(
            &solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10., 20.).unwrap(),
            &solidcraft_kernel::cylinder(-Vec3::Z, Vec3::Z, 8., 22.).unwrap(),
            solidcraft_kernel::BoolOp::Cut,
        )
        .unwrap()
        .unwrap();
        let half = solidcraft_kernel::boolean(
            &tube,
            &solidcraft_kernel::box_solid(Vec3::new(-20., -20., -1.), Vec3::new(20., 0., 21.)).unwrap(),
            solidcraft_kernel::BoolOp::Cut,
        )
        .unwrap()
        .unwrap();
        let block = solidcraft_kernel::box_solid(Vec3::new(-10., -10., 0.), Vec3::new(10., 10., 20.)).unwrap();
        let rounded = solidcraft_kernel::fillet(&block, &[Vec3::new(10., 10., 10.)], 5.).unwrap();
        let diagonal = Vec3::new(1., 1., 0.).normalized().unwrap();
        let on_corner = Plane::new(Vec3::new(5., 5., 0.) + diagonal * 5., Vec3::new(-1., 1., 0.).normalized().unwrap(), Vec3::Z).unwrap();
        let section = Region2 {
            outer: Loop2::polygon(&[
                Vec2::new(0., 0.),
                Vec2::new(10., 0.),
                Vec2::new(10., 20.),
                Vec2::new(14., 20.),
                Vec2::new(14., 25.),
                Vec2::new(0., 25.),
            ]),
            holes: vec![],
        };
        let side = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let flanged = solidcraft_kernel::revolve(&side, &[section], Vec2::ZERO, Vec2::new(0., 1.), std::f64::consts::TAU).unwrap().remove(0);
        let circle = Region2 { outer: Loop2::circle(Vec2::new(0., 7.5), 2.), holes: vec![] };
        // A sector of a tube from 60° to 180°, extruded from its section: its wall's form is the
        // section arc's own, two arcs of 60° from where it starts, not its frame's quarter grid.
        let (t0, t1) = (std::f64::consts::FRAC_PI_3, std::f64::consts::PI);
        let at = |rho: f64, t: f64| Vec2::new(rho * t.det_cos(), rho * t.det_sin());
        let ring = Loop2 {
            segs: vec![
                Seg2::Arc { center: Vec2::ZERO, radius: 10., start: t0, sweep: t1 - t0 },
                Seg2::Line { a: at(10., t1), b: at(8., t1) },
                Seg2::Arc { center: Vec2::ZERO, radius: 8., start: t1, sweep: t0 - t1 },
                Seg2::Line { a: at(8., t0), b: at(10., t0) },
            ],
        };
        let sector = solidcraft_kernel::extrude(&Plane::XY, &[Region2 { outer: ring, holes: vec![] }], 0., 20.).unwrap().remove(0);
        let rec = sector.record();
        let wall = rec.faces.iter().position(|f| matches!(f.surface, Surface::Cylinder { radius, .. } if (radius - 10.).abs() < 1e-9)).unwrap();
        let Surface::Cylinder { frame, .. } = &rec.faces[wall].surface else { panic!("a cylinder") };
        let own = OnForm::of(frame, Vec3::ZERO, Vec3::Z, Vec3::X, Vec3::Y)
            .and_then(|w| w.on_face(rec.faces[wall].nurbs.as_deref().unwrap(), frame, Vec3::ZERO, Vec3::Z))
            .unwrap();
        assert!(own.phi < QUARTER - 0.1, "{own:?} {:?}", rec.faces[wall].nurbs);
        let under_flange =
            Region2 { outer: Loop2::polygon(&[Vec2::new(-2., 15.), Vec2::new(2., 15.), Vec2::new(2., 19.5), Vec2::new(-2., 19.5)]), holes: vec![] };
        for (body, sketch, r, region) in [
            (&half, plane(), 10., profile()),
            (&half, plane(), 10., circle.clone()),
            (&sector, plane(), 10., profile()),
            (&sector, plane(), 10., circle.clone()),
            (&rounded, on_corner, 5., profile()),
            (&flanged, plane(), 10., under_flange),
        ] {
            let before = volume(body);
            for depth in [1., -1.] {
                let rr: f64 = r + depth;
                let result = emboss_cylinder(body, &sketch, std::slice::from_ref(&region), depth).unwrap();
                assert_eq!(result.shell_count(), 1);
                assert!(result.validity().is_empty());
                let want = depth.signum() * region.area() * (rr * rr - r * r).abs() / (2. * r);
                let change = volume(&result) - before;
                assert!((change - want).abs() < 1e-6 * region.area(), "r {r} depth {depth}: {change} vs {want}");
            }
        }
        // Past the half tube's bore, past the rounded corner's face, past the flange's wall.
        let e = emboss_cylinder(&half, &plane(), &[profile()], -2.5).unwrap_err();
        assert!(e.to_string().contains("breaks through"), "{e}");
        let wide =
            Region2 { outer: Loop2::polygon(&[Vec2::new(-5., 5.), Vec2::new(5., 5.), Vec2::new(5., 10.), Vec2::new(-5., 10.)]), holes: vec![] };
        // Wider than the rounded corner: the wrap carries on onto the box's faces either side
        // (#5358), the corner's quarter turn a slice of a ring and the rest flat.
        let across = emboss_cylinder(&rounded, &on_corner, &[wide], 1.).map(|b| volume(&b) - volume(&rounded));
        let quarter = 2.5 * std::f64::consts::PI;
        let want = quarter * 5. * (36. - 25.) / 10. + (10. - quarter) * 5.;
        assert!(across.as_ref().is_ok_and(|c| (c - want).abs() < 1e-6), "{across:?} vs {want}");
        let tall =
            Region2 { outer: Loop2::polygon(&[Vec2::new(-2., 15.), Vec2::new(2., 15.), Vec2::new(2., 21.), Vec2::new(-2., 21.)]), holes: vec![] };
        assert!(emboss_cylinder(&flanged, &plane(), &[tall], 1.).is_err());
        // A cup with a post in it: its bore can be raised towards the post, not into it.
        let cup = solidcraft_kernel::boolean(
            &solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 20., 20.).unwrap(),
            &solidcraft_kernel::cylinder(Vec3::Z * 5., Vec3::Z, 12., 16.).unwrap(),
            solidcraft_kernel::BoolOp::Cut,
        )
        .unwrap()
        .unwrap();
        let cup = solidcraft_kernel::boolean(
            &cup,
            &solidcraft_kernel::cylinder(Vec3::Z * 4., Vec3::Z, 10., 16.).unwrap(),
            solidcraft_kernel::BoolOp::Union,
        )
        .unwrap()
        .unwrap();
        let bore = Plane::new(Vec3::Y * 12., -Vec3::X, Vec3::Z).unwrap();
        let low =
            Region2 { outer: Loop2::polygon(&[Vec2::new(-2., 10.), Vec2::new(2., 10.), Vec2::new(2., 15.), Vec2::new(-2., 15.)]), holes: vec![] };
        let raised = emboss_cylinder(&cup, &bore, std::slice::from_ref(&low), 1.).unwrap();
        assert!(raised.validity().is_empty());
        let e = emboss_cylinder(&cup, &bore, &[low], 3.).unwrap_err();
        assert!(e.to_string().contains("runs into"), "{e}");
        let rect = |x0: f64, x1: f64, y0: f64, y1: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]),
            holes: vec![],
        };
        let sides = [rect(-6., -3., 10., 15.), rect(3., 6., 10., 15.)];
        // A pin standing in a cup's bore near its wall: text raised either side of it, clear of
        // it though the box round both profiles holds it, is kept; text over it is refused.
        let pinned = solidcraft_kernel::boolean(
            &solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 20., 20.).unwrap(),
            &solidcraft_kernel::cylinder(Vec3::Z * 5., Vec3::Z, 12., 16.).unwrap(),
            solidcraft_kernel::BoolOp::Cut,
        )
        .unwrap()
        .unwrap();
        let pinned = solidcraft_kernel::boolean(
            &pinned,
            &solidcraft_kernel::cylinder(Vec3::new(0., 10.5, 4.), Vec3::Z, 1., 16.).unwrap(),
            solidcraft_kernel::BoolOp::Union,
        )
        .unwrap()
        .unwrap();
        assert_eq!(pinned.shell_count(), 1);
        let either_side = emboss_cylinder(&pinned, &bore, &sides, 1.5).unwrap();
        assert!(either_side.validity().is_empty());
        let want = 30. * (144. - 10.5 * 10.5) / 24.;
        assert!((volume(&either_side) - volume(&pinned) - want).abs() < 1e-6 * 30., "{}", volume(&either_side) - volume(&pinned));
        let e = emboss_cylinder(&pinned, &bore, &[rect(-1., 1., 10., 15.)], 1.5).unwrap_err();
        assert!(e.to_string().contains("runs into"), "{e}");
        // Material a fiftieth of a millimetre off the wall, inside the footprint: a raise of 5
        // runs into it (a check kept off the wall by a hundredth of the depth missed it).
        let at = |rho: f64, t: f64| Vec2::new(rho * t.det_cos(), rho * t.det_sin());
        let (t0, t1) = (1.2, 1.9);
        let film = Loop2 {
            segs: vec![
                Seg2::Arc { center: Vec2::ZERO, radius: 10.03, start: t0, sweep: t1 - t0 },
                Seg2::Line { a: at(10.03, t1), b: at(10.02, t1) },
                Seg2::Arc { center: Vec2::ZERO, radius: 10.02, start: t1, sweep: t0 - t1 },
                Seg2::Line { a: at(10.02, t0), b: at(10.03, t0) },
            ],
        };
        let film = solidcraft_kernel::extrude(&Plane::XY, &[Region2 { outer: film, holes: vec![] }], 5., 10.).unwrap().remove(0);
        let filmed = solidcraft_kernel::boolean(&half, &film, solidcraft_kernel::BoolOp::Union).unwrap().unwrap();
        assert!(emboss_cylinder(&half, &plane(), &[profile()], 5.).is_ok());
        let e = emboss_cylinder(&filmed, &plane(), &[profile()], 5.).unwrap_err();
        assert!(e.to_string().contains("runs into"), "{e}");
        // A slot from the bore into the half tube's wall, short of its outside: text sunk either
        // side of it is kept; text over it breaks into it.
        let slotted_bore = solidcraft_kernel::boolean(
            &half,
            &solidcraft_kernel::box_solid(Vec3::new(-0.5, 0., 4.), Vec3::new(0.5, 9.5, 16.)).unwrap(),
            solidcraft_kernel::BoolOp::Cut,
        )
        .unwrap()
        .unwrap();
        assert_eq!(slotted_bore.shell_count(), 1);
        let low_sides = [rect(-6., -3., 5., 10.), rect(3., 6., 5., 10.)];
        let sunk = emboss_cylinder(&slotted_bore, &plane(), &low_sides, -1.).unwrap();
        assert!(sunk.validity().is_empty());
        let want = -30. * (100. - 81.) / 20.;
        assert!((volume(&sunk) - volume(&slotted_bore) - want).abs() < 1e-6 * 30., "{}", volume(&sunk) - volume(&slotted_bore));
        let e = emboss_cylinder(&slotted_bore, &plane(), &[rect(-1., 1., 5., 10.)], -1.).unwrap_err();
        assert!(e.to_string().contains("breaks through"), "{e}");
        // Beside a profile reaching the wall's end (cut as its cavity, #32011), the one over the
        // slot is still refused.
        let e = emboss_cylinder(&slotted_bore, &plane(), &[rect(-1., 1., 5., 10.), rect(3., 6., 0., 2.)], -1.).unwrap_err();
        assert!(e.to_string().contains("breaks through"), "{e}");
        // Two walls of radius 10 either side of a groove: the pick chooses.
        let ring = solidcraft_kernel::boolean(
            &solidcraft_kernel::cylinder(Vec3::Z * 14., Vec3::Z, 11., 2.).unwrap(),
            &solidcraft_kernel::cylinder(Vec3::Z * 13., Vec3::Z, 8., 4.).unwrap(),
            solidcraft_kernel::BoolOp::Cut,
        )
        .unwrap()
        .unwrap();
        let grooved =
            solidcraft_kernel::boolean(&solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10., 30.).unwrap(), &ring, solidcraft_kernel::BoolOp::Cut)
                .unwrap()
                .unwrap();
        // The profile reaches only the lower wall, so it needs no pick; one reaching both does.
        let low_wall = emboss_cylinder(&grooved, &plane(), &[profile()], 1.).unwrap();
        assert!((volume(&low_wall) - volume(&grooved) - 21.).abs() < 1e-6 * 20.);
        let across =
            Region2 { outer: Loop2::polygon(&[Vec2::new(-2., 10.), Vec2::new(2., 10.), Vec2::new(2., 18.), Vec2::new(-2., 18.)]), holes: vec![] };
        let e = emboss_cylinder(&grooved, &plane(), std::slice::from_ref(&across), 1.).unwrap_err();
        assert!(e.to_string().contains("ambiguous"), "{e}");
        let low_wall = emboss_cylinder_at(&grooved, Vec3::Y * 10. + Vec3::Z * 7.5, &plane(), &[profile()], 1.).unwrap();
        assert!((volume(&low_wall) - volume(&grooved) - 21.).abs() < 1e-6 * 20.);
        assert!(emboss_cylinder_at(&grooved, Vec3::Y * 10. + Vec3::Z * 20., &plane(), &[profile()], 1.).is_err());
        // A wall split by two shallow slots into two faces of one cylinder and height: a pick on
        // the other face does not name the face the sketch touches.
        let slot = |lo: Vec3, hi: Vec3| solidcraft_kernel::box_solid(lo, hi).unwrap();
        let slotted = solidcraft_kernel::boolean(
            &solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10., 20.).unwrap(),
            &slot(Vec3::new(-1., -20., -1.), Vec3::new(1., -8., 21.)),
            solidcraft_kernel::BoolOp::Cut,
        )
        .unwrap()
        .unwrap();
        let slotted = solidcraft_kernel::boolean(&slotted, &slot(Vec3::new(8., -1., -1.), Vec3::new(20., 1., 21.)), solidcraft_kernel::BoolOp::Cut)
            .unwrap()
            .unwrap();
        assert_eq!(slotted.shell_count(), 1);
        let on_face = emboss_cylinder_at(&slotted, Vec3::new(0., 10., 10.), &plane(), &[profile()], 1.).unwrap();
        assert!((volume(&on_face) - volume(&slotted) - 21.).abs() < 1e-6 * 20.);
        let other = Vec3::new(1., -1., 0.).normalized().unwrap() * 10. + Vec3::Z * 10.;
        let e = emboss_cylinder_at(&slotted, other, &plane(), &[profile()], 1.).unwrap_err();
        assert!(e.to_string().contains("no longer identifies"), "{e}");
    }

    /// #29417: a band that wraps almost all the way round a cylinder (leaving a thin gap, even
    /// starting off a quarter line where the unturned cap cylinder would span five quarters)
    /// builds a valid solid with that gap; a band that wraps the full circumference (or within
    /// tolerance of it) builds a closed ring rib or groove; and a band wider than one turn is
    /// refused cleanly.
    #[test]
    fn near_full_turn_and_full_circumference_bands_wrap_cleanly() {
        let circle = |r: f64| Loop2 { segs: vec![Seg2::Arc { center: Vec2::ZERO, radius: r, start: 0.0, sweep: std::f64::consts::TAU }] };
        let rect = |x0: f64, x1: f64, y0: f64, y1: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]),
            holes: vec![],
        };
        let r = 20.0_f64;
        let turn = std::f64::consts::TAU * r;
        let cyl = solidcraft_kernel::extrude(&Plane::XY, &[Region2 { outer: circle(r), holes: vec![] }], 0.0, 50.0).unwrap().remove(0);
        let before = volume(&cyl);
        let pl = Plane { origin: Vec3::new(0.0, r, 25.0), x: Vec3::new(-1.0, 0.0, 0.0), y: Vec3::Z };

        // Exact #29417 width (2 * 3.14 * 20 = 125.6 mm, ~0.0637 mm gap) across starting angles
        // including off-quarter-line (-10.0) and on-quarter-line (0.0), plus tighter sliver gaps
        // down to just above the body's closing tolerance, for both emboss and deboss.
        let body_tol = cyl.tolerance();
        for (x0, width) in [(-10.0, 125.6), (0.0, 125.6), (-62.8, 125.6), (17.0, 125.6), (-10.0, turn - 1e-3), (-10.0, turn - 3.0 * body_tol)] {
            let band = rect(x0, x0 + width, -5.0, 5.0);
            for depth in [1.0, -1.0] {
                let rr = r + depth;
                let res = emboss_cylinder(&cyl, &pl, std::slice::from_ref(&band), depth)
                    .unwrap_or_else(|e| panic!("x0={x0} width={width} depth={depth}: {e}"));
                assert!(res.validity().is_empty(), "x0={x0} width={width} depth={depth}");
                assert_eq!(res.shell_count(), 1);
                assert_eq!(res.face_count(), 8);
                let want = depth.signum() * width * 10.0 * (rr * rr - r * r).abs() / (2.0 * r);
                let got = volume(&res) - before;
                assert!((got - want).abs() < 1e-4, "x0={x0} width={width} depth={depth}: {got} vs {want}");
            }
        }

        // Full-circumference bands (exact and within tolerance) build closed ring ribs and grooves.
        for width in [turn, turn - body_tol, turn + body_tol] {
            let band = rect(-10.0, -10.0 + width, -5.0, 5.0);
            assert!(infer_cylinder_emboss(&cyl, &pl, std::slice::from_ref(&band), 1.0).unwrap().is_some());
            for depth in [1.0, -1.0] {
                let rr = r + depth;
                let res = emboss_cylinder(&cyl, &pl, std::slice::from_ref(&band), depth)
                    .unwrap_or_else(|e| panic!("full width={width} depth={depth}: {e}"));
                assert!(res.validity().is_empty(), "full width={width} depth={depth}");
                assert_eq!(res.shell_count(), 1);
                assert_eq!(res.face_count(), 7);
                let want = depth.signum() * std::f64::consts::PI * (rr * rr - r * r).abs() * 10.0;
                let got = volume(&res) - before;
                assert!((got - want).abs() < 1e-6, "full width={width} depth={depth}: {got} vs {want}");
            }
        }

        // Multiple stacked full-circumference grooves in one sketch.
        let double = [rect(-10.0, -10.0 + turn, -15.0, -10.0), rect(0.0, turn, 10.0, 15.0)];
        let grooved = emboss_cylinder(&cyl, &pl, &double, -1.5).unwrap();
        assert!(grooved.validity().is_empty());
        assert_eq!(grooved.shell_count(), 1);
        assert_eq!(grooved.face_count(), 11);
        let rr = r - 1.5;
        let want = -std::f64::consts::PI * (r * r - rr * rr) * 10.0;
        assert!(((volume(&grooved) - before) - want).abs() < 1e-6);

        // Full-circumference rib and groove inside a coaxial bore.
        let r_bore = 12.0_f64;
        let sleeve =
            solidcraft_kernel::extrude(&Plane::XY, &[Region2 { outer: circle(r), holes: vec![circle(r_bore)] }], 0.0, 50.0).unwrap().remove(0);
        let sleeve_vol = volume(&sleeve);
        let bore_pl = Plane { origin: Vec3::new(0.0, r_bore, 25.0), x: Vec3::X, y: Vec3::Z };
        let bore_band = rect(-5.0, -5.0 + std::f64::consts::TAU * r_bore, -4.0, 4.0);
        for depth in [1.0, -1.0] {
            let rr = r_bore - depth;
            let res =
                emboss_cylinder(&sleeve, &bore_pl, std::slice::from_ref(&bore_band), depth).unwrap_or_else(|e| panic!("bore depth={depth}: {e}"));
            assert!(res.validity().is_empty(), "bore depth={depth}");
            assert_eq!(res.shell_count(), 1);
            assert_eq!(res.face_count(), 8);
            let want = depth.signum() * std::f64::consts::PI * (rr * rr - r_bore * r_bore).abs() * 8.0;
            assert!(((volume(&res) - sleeve_vol) - want).abs() < 1e-6, "bore depth={depth}");
        }

        // Near-full-turn fitted (rounded-end) band spanning >270° off a quarter line.
        let slot_r = 3.0_f64;
        let slot_span = 110.0_f64; // total width 116 mm = 332° on R=20, starting at x = -10 (-28.6°)
        let slot = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line { a: Vec2::new(-10.0 + slot_r, -slot_r), b: Vec2::new(-10.0 + slot_r + slot_span, -slot_r) },
                    Seg2::Arc {
                        center: Vec2::new(-10.0 + slot_r + slot_span, 0.0),
                        radius: slot_r,
                        start: -std::f64::consts::FRAC_PI_2,
                        sweep: std::f64::consts::PI,
                    },
                    Seg2::Line { a: Vec2::new(-10.0 + slot_r + slot_span, slot_r), b: Vec2::new(-10.0 + slot_r, slot_r) },
                    Seg2::Arc {
                        center: Vec2::new(-10.0 + slot_r, 0.0),
                        radius: slot_r,
                        start: std::f64::consts::FRAC_PI_2,
                        sweep: std::f64::consts::PI,
                    },
                ],
            },
            holes: vec![],
        };
        let slot_area = slot_span * (2.0 * slot_r) + std::f64::consts::PI * slot_r * slot_r;
        for depth in [1.0, -1.0] {
            let rr = r + depth;
            let res = emboss_cylinder(&cyl, &pl, std::slice::from_ref(&slot), depth).unwrap_or_else(|e| panic!("fitted slot depth={depth}: {e}"));
            assert!(res.validity().is_empty(), "fitted slot depth={depth}");
            assert_eq!(res.shell_count(), 1);
            let want = depth.signum() * slot_area * (rr * rr - r * r).abs() / (2.0 * r);
            let got = volume(&res) - before;
            assert!((got - want).abs() < 1e-3, "fitted slot depth={depth}: {got} vs {want}");
        }

        // A band visibly wider than the full circumference is refused clearly, never as a broken manifold.
        let too_wide = rect(-10.0, -10.0 + turn + 1.0, -5.0, 5.0);
        let err = emboss_cylinder(&cyl, &pl, &[too_wide], 1.0).unwrap_err().to_string();
        assert!(err.contains("full turn"), "{err}");
        assert!(!err.contains("closed manifold"), "{err}");
    }

    /// A box `[0, 10] x [0, 10] x [0, 5]`.
    fn square_block() -> Body {
        let p = [Vec2::new(0., 0.), Vec2::new(10., 0.), Vec2::new(10., 10.), Vec2::new(0., 10.)];
        let segs = (0..4).map(|i| Seg2::Line { a: p[i], b: p[(i + 1) % 4] }).collect();
        solidcraft_kernel::extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0., 5.).unwrap().remove(0)
    }

    /// One straight edge held as a spline of very many points: each is one comparison, so the
    /// span of the faces on it is read however many there are.
    #[test]
    fn a_span_is_read_from_an_edge_of_very_many_points() {
        use solidcraft_kernel::api::record::brep::Curve as Record;
        let block = square_block();
        let mut record = block.record().clone();
        let ends: Vec<_> = record.vertices.iter().map(|v| v.point).collect();
        let edge = record.edges.iter_mut().find(|e| matches!(e.curve, Record::Line { .. })).unwrap();
        let ([t0, t1], [a, b]) = (edge.interval, edge.vertices.map(|v| Vec3::from(ends[v as usize])));
        let last: u32 = 100_000;
        let along = |k: u32| f64::from(k) / f64::from(last);
        let mut knots = vec![t0];
        knots.extend((0..=last).map(|k| t0 + (t1 - t0) * along(k)));
        knots.push(t1);
        edge.curve = Record::Spline {
            knots,
            points: (0..=last)
                .map(|k| {
                    let p = a + (b - a) * along(k);
                    [p.x, p.y, p.z]
                })
                .collect(),
        };
        let dense = Body::from_record(record).unwrap();
        assert_eq!(dense.face_count(), 6);
        for face in 0..6 {
            let span = |body: &Body| face_axial_bounds(body, face, Vec3::ZERO, Vec3::Z).unwrap().unwrap();
            let (got, want) = (span(&dense), span(&block));
            assert!((got.0 - want.0).abs() < 1e-9 && (got.1 - want.1).abs() < 1e-9, "{got:?} {want:?}");
        }
    }

    #[test]
    fn a_face_with_more_edges_than_the_limit_is_refused() {
        let block = square_block();
        let four = |f: &usize| block.topology().face_edge_loops(*f).is_some_and(|l| l.iter().map(Vec::len).sum::<usize>() == 4);
        let face = (0..block.face_count()).find(four).unwrap();
        let at = |limit| face_edges(&block, face, limit).collect::<Result<Vec<_>>>();
        assert_eq!(at(4).unwrap().len(), 4);
        assert!(at(3).unwrap_err().to_string().contains("work limit"));
    }

    /// #30309: a profile as wide as the wall's circumference that is not built as a ring is
    /// refused with what is in its way and what to change, raised or sunk: a curved edge, a
    /// hole, a shape other than a rectangle, an end face it reaches, a second band it touches,
    /// or a profile beside it that is not a band. The issue's own sizes: a wall of radius 25 and
    /// height 40, a profile 10 tall, 2 deep. With four straight edges the profile still builds
    /// its ring, which sunk removes π (25² - 23²) × 10 and raised adds π (27² - 25²) × 10.
    #[test]
    fn a_full_turn_profile_that_cannot_close_into_a_ring_is_refused_with_what_to_change() {
        let circle = |r: f64| Loop2 { segs: vec![Seg2::Arc { center: Vec2::ZERO, radius: r, start: 0.0, sweep: std::f64::consts::TAU }] };
        let polygon = |points: &[(f64, f64)]| Loop2::polygon(&points.iter().map(|(x, y)| Vec2::new(*x, *y)).collect::<Vec<_>>());
        let region = |points: &[(f64, f64)]| Region2 { outer: polygon(points), holes: vec![] };
        let r = 25.0_f64;
        let turn = std::f64::consts::TAU * r;
        // The wall runs from 20 below the sketch's origin to 20 above it.
        let cyl = solidcraft_kernel::extrude(&Plane::XY, &[Region2 { outer: circle(r), holes: vec![] }], 0.0, 40.0).unwrap().remove(0);
        let pl = Plane { origin: Vec3::new(0.0, r, 20.0), x: Vec3::new(-1.0, 0.0, 0.0), y: Vec3::Z };
        let (x0, x1) = (-0.5 * turn, 0.5 * turn);
        let band = region(&[(x0, -5.0), (x1, -5.0), (x1, 5.0), (x0, 5.0)]);

        // The band with its upper rim an arc that rises 2 at the middle (the issue's), or a cubic.
        let (half, rise) = (0.5 * turn, 2.0_f64);
        let radius = (half * half + rise * rise) / (2.0 * rise);
        let arc = Seg2::Arc {
            center: Vec2::new(0.0, 5.0 + rise - radius),
            radius,
            start: std::f64::consts::FRAC_PI_2 - (half / radius).det_asin(),
            sweep: 2.0 * (half / radius).det_asin(),
        };
        assert!(arc.start().dist(Vec2::new(x1, 5.0)) < 1e-9 && arc.end().dist(Vec2::new(x0, 5.0)) < 1e-9);
        let cubic = Seg2::Cubic { p0: Vec2::new(x1, 5.0), p1: Vec2::new(x1 - 20.0, 8.0), p2: Vec2::new(x0 + 20.0, 8.0), p3: Vec2::new(x0, 5.0) };
        let curved = |top: Seg2| Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line { a: Vec2::new(x0, -5.0), b: Vec2::new(x1, -5.0) },
                    Seg2::Line { a: Vec2::new(x1, -5.0), b: Vec2::new(x1, 5.0) },
                    top,
                    Seg2::Line { a: Vec2::new(x0, 5.0), b: Vec2::new(x0, -5.0) },
                ],
            },
            holes: vec![],
        };
        let holed = Region2 { outer: band.outer.clone(), holes: vec![polygon(&[(0.0, -2.0), (0.0, 2.0), (6.0, 2.0), (6.0, -2.0)])] };
        let slanted = region(&[(x0, -5.0), (x1 - 4.0, -5.0), (x1, 5.0), (x0 + 4.0, 5.0)]);
        let stepped = region(&[(x0, -5.0), (x1, -5.0), (x1, 5.0), (x0 + 10.0, 5.0), (x0 + 10.0, 3.0), (x0, 3.0)]);
        // Its lower rim on the wall's end face; the upper rim, clear of both ends, goes first.
        let at_end = region(&[(x1, -15.0), (x0, -15.0), (x0, -20.0), (x1, -20.0)]);
        let lower = region(&[(x0, -5.0), (x1, -5.0), (x1, 0.0), (x0, 0.0)]);
        let upper = region(&[(x0, 0.0), (x1, 0.0), (x1, 5.0), (x0, 5.0)]);
        let badge = region(&[(0.0, 10.0), (4.0, 10.0), (4.0, 14.0), (0.0, 14.0)]);

        let curve = "cylinder emboss: a profile that wraps a full turn cannot have a curved edge yet; give it straight edges, two round the wall and two along the axis, or make it narrower than the wall's circumference";
        let hole = "cylinder emboss: a profile that wraps a full turn cannot have a hole yet; remove the hole or make the profile narrower than the wall's circumference";
        let shape = "cylinder emboss: a profile that wraps a full turn cannot be any shape but a rectangle yet; give it four straight edges, two round the wall and two along the axis, or make it narrower than the wall's circumference";
        let end = "cylinder emboss: a profile that wraps a full turn cannot reach an end face of the cylindrical wall yet; end it short of the end face or make it narrower";
        let touch = "cylinder emboss: two profiles that wrap a full turn cannot touch or overlap along the axis; leave a gap between them or draw them as one profile";
        let beside = "cylinder emboss: a profile that wraps a full turn cannot be embossed together with one that does not close into a ring yet; emboss it on its own";
        let cases: [(&str, Vec<Region2>, &str); 9] = [
            ("arc", vec![curved(arc)], curve),
            ("cubic", vec![curved(cubic)], curve),
            ("hole", vec![holed], hole),
            ("slanted", vec![slanted], shape),
            ("stepped", vec![stepped], shape),
            ("at an end face", vec![at_end], end),
            ("touching", vec![lower, upper], touch),
            ("band, then badge", vec![band.clone(), badge.clone()], beside),
            ("badge, then band", vec![badge, band.clone()], beside),
        ];
        // Every case is tried, so a failure lists each profile that got another answer.
        let mut wrong = Vec::new();
        for (name, regions, want) in &cases {
            for depth in [2.0, -2.0] {
                let said = match emboss_cylinder(&cyl, &pl, regions, depth) {
                    Ok(_) => "built".to_string(),
                    Err(e) => e.to_string(),
                };
                if said != format!("invalid input: {want}") {
                    wrong.push(format!("{name}, depth {depth}: {said}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        // The rectangle itself closes into a ring, 10 tall: π |rr² - r²| × 10, added or removed.
        for depth in [2.0, -2.0] {
            let rr = r + depth;
            let ring = emboss_cylinder(&cyl, &pl, std::slice::from_ref(&band), depth).unwrap();
            assert!(ring.validity().is_empty() && ring.shell_count() == 1);
            let want = std::f64::consts::PI * (rr * rr - r * r) * 10.0;
            assert!((volume(&ring) - volume(&cyl) - want).abs() < 1e-6, "{depth}: {} vs {want}", volume(&ring) - volume(&cyl));
        }
    }
}
