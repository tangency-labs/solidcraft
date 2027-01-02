//! Not upstream (the Dutchman stress corpus's Shell family: S0003, S0012, S0061): an inward
//! shell of a solid with a feature narrower than twice the wall.
//!
//! A pin, boss or pad no wider than twice the wall holds no cavity: every point in it lies
//! within the wall of its own sides. The offset still offsets the feature's faces, and their
//! offsets collapse (a round's offset by its radius or more), close an edge to nothing, or
//! meet across the feature, and the shell is refused for it. That refusal is sound for the
//! offset, but the hollow is well defined: it is the hollow of the body without the
//! feature. Over a planar footprint, the offset of the face the feature stands on runs on
//! across the footprint, so the offset (mitred, as this kernel's is) of the body is the
//! offset of the body with the feature taken off.
//!
//! [`shell_taking_off_thin_features`] takes such a feature off (solidcore's own defeature,
//! [`defeature_and_rebuild`], its footprint capped with a plane on both sides), shells what
//! is left, and joins the feature back on, solid. A feature is a set of faces, at most half
//! the body's, reached from a face across convex edges (a feature's own faces meet at convex
//! edges; the face it stands on meets it at concave ones), and across concave edges where
//! neither face is a plane (a thread's flank and root: the face a feature stands on is a
//! plane); the smallest are tried first, one
//! at a time, until the shell of what is left builds. A set of more than half the faces (a
//! lofted neck of five faces on a cylinder of three, solidcraft#22790) is a feature only by
//! an exact certificate that it holds no cavity: it stands on a hole in one planar face and
//! lies between two planes square to that face, at most twice the wall apart. A single face
//! is a feature only where its inset collapses and it meets the faces it stands on at creases
//! (a dome, a sphere's cap on a face, inset by its radius or more): its offset has no surface
//! at all, so the offset of the body is the offset of the body without it. One is taken off
//! only where that certificate holds, or the room test finds no cavity in it ([`feature_wall_room`] shows no witness: the
//! room test proves a cavity, it does not prove there is none; it asks for a thousandth of the
//! wall beyond it, so a feature a few micrometres wider than two walls is still one the wall
//! fills, where a shell keeps a cavity from 1e-4 on), and only where the wall under its
//! footprint is then no thicker than asked ([`thicker_under_a_cap`]: a low dome wider than two
//! walls has no room of its own, but the hollow of the body rises into it,
//! solidcraft#36479), or where the refusal is one SolidCraft 0.69.0 already took such a
//! feature off for ([`Wide`]), and then the caller is told where the wall is thicker and by how
//! much ([`ThickWall`]); and the whole result stands
//! only if every step builds; otherwise the caller's refusal stands. The features with a face
//! whose inset collapses come off together, first, before one shell of what is left
//! (solidcore#3353).
//!
//! A shell with open faces takes them off the same way where the feature has no part in the
//! opening: none of its faces is open, and it stands on no open face ([`clear_of`]). An open
//! face only takes the wall behind itself away: every point of the feature is still within the
//! wall of the feature's own sides, all kept, and the face it stands on is kept, so its offset
//! runs on across the footprint as in a closed shell. A feature on an open face would be left
//! standing on nothing, so that refusal stands.
//!
//! The cap lies on the plane of the face the feature stands on, so the body with the feature
//! taken off is that face run on across the footprint: the cap's rim, an edge between two
//! faces on one plane, is taken out before the shell ([`remove_cap_rims`]). Left in, it
//! pinched the face where the footprint touches the face's outer edge (a boss whose side is
//! tangent to that edge, or within the contact tolerance of it, solidcraft#22785), and the
//! offset, which moves that touching vertex along both loops, refused the edge as vanishing.
//! Where the footprint touches another feature's (two bosses side by side), the two share one
//! hole of that face, and are parted first ([`part_from_neighbours`], solidcraft#18284).
//!
//! Bosses that overlap in a row are a feature too where the wall parts their insets
//! ([`parted_row`], solidcraft#18284), though each may hold a hollow: they come off and go back
//! on the same way, and each boss's own column is then cut out ([`shell_with_parted_columns`]).

use std::collections::BTreeSet;

use crate::blend::feature_executive::{defeature_and_rebuild, remove_patch_rims, RebuildBrepType};
use crate::boolean::api_brep::{boolean_difference, boolean_union};
use crate::error::offset::OffsetFailure;
use crate::error::{Reason, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::offset::boss_over_edge::shell_hollowing_bosses;
use crate::offset::broken_pocket::{shell_growing_pockets, shell_keeping_the_dome};
use crate::offset::offset_executive::consumed::{
    beyond_shoulder, has_one_sided_tab, plane, within_width, Plane,
};
use crate::offset::offset_executive::p2::{
    inset_face_collapses, inset_face_folds, shell_brep_simple_reporting, ShellOptions, SimpleShell,
};
use crate::offset::offset_executive::shallow_edges::finer_tangency;
use crate::offset::wall_room::{feature_wall_room, thicker_under_a_cap, WallRoom};
use crate::primitive::api_primitives::{create_cylinder_on, create_sphere};
use crate::query::distance_bound::face_distance_lower_bound;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p1::regions;
use crate::topology::brep::p2::{is_closed_manifold, is_manifold_solid};
use crate::topology::brep::validation::{standing, tolerance_too_wide};
use crate::topology::brep::vertex_fans::split_kept_face_pinches;
use crate::topology::edgeuse::{p1 as eu1, p2 as eu2};
use crate::topology::face::p3::set_tolerance as face_set_tolerance;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, loopuse, vertex, Brep, EdgeId, FaceId};

pub use crate::offset::offset_faces::SharpInside;
pub use crate::offset::wall_room::ThickWall;

/// What a shell made otherwise than asked, for the caller to say beside the body: nothing for most
/// shells.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShellNotes {
    /// Each place where a feature the shell left solid leaves the wall thicker than asked
    /// (solidcraft#36479).
    pub walls: Vec<ThickWall>,
    /// The outer rounds whose inside corner is sharp, as the round left inside is too small to
    /// build (solidcraft#30027).
    pub sharp_inside: Vec<SharpInside>,
}

/// The most features one shell takes off.
pub(super) const MAX_FEATURES: usize = 16;

/// The most directions [`thin_on_a_planar_foot`] tries a slab in.
const MAX_DIRECTIONS: usize = 64;

/// The angle within which two faces at an edge count as tangent (degrees): a tangent edge is
/// not crossed, so a feature is never grown across a blend into the face it stands on.
pub(in crate::offset) const TANGENT_DEG: f64 = 0.5;

/// Whether `e` is the refusal of an offset by a feature narrower than twice the wall: a face
/// whose offset collapses (a plane narrower than the wall too), folds, or meets its opposite
/// face, or an edge whose offset closes to nothing. An offset not certified either way counts
/// too: since the fold search gives up early on a narrow patch (solidcraft#35632), it answers
/// so for some folds it named before, and the shell without the feature is built and checked
/// all the same.
#[must_use]
pub fn refused_for_a_thin_feature(e: &SolidError) -> bool {
    matches!(
        e.failure().map(|f| &f.reason),
        Some(Reason::Offset(
            OffsetFailure::Collapses { .. }
                | OffsetFailure::NarrowerThanWall { .. }
                | OffsetFailure::EdgeVanishes { .. }
                | OffsetFailure::WallsMeetAcross { .. }
                | OffsetFailure::Folds { .. }
                | OffsetFailure::NotCertified { .. }
        ))
    )
}

/// Whether `e` is the refusal of an offset whose loops cross in a way it does not resolve.
fn loops_cross(e: &SolidError) -> bool {
    matches!(
        e.failure().map(|f| &f.reason),
        Some(Reason::Offset(OffsetFailure::LoopsCross { .. }))
    )
}

/// Whether a shell may leave solid a feature the wall under which is then thicker than asked
/// ([`thicker_under_a_cap`], solidcraft#36479). SolidCraft 0.69.0 did, silently, for every
/// refusal it took a feature off for: an offset that collapses, folds or meets its opposite, or
/// an edge of it that vanishes. Designs saved with such a part keep it, and the shell says where
/// the wall is thicker. It refused an offset not certified either way, so that one still
/// refuses the shell, unless the face does fold: the search for the fold gives up early now
/// (solidcraft#35632), and 0.69.0's found it ([`inset_face_folds`]).
struct Wide {
    /// The offsets not certified so far, each with the body it is of: not looked into until a
    /// wide feature turns up.
    unsettled: Vec<(Brep, FaceId)>,
    /// Whether one of them was found not to fold.
    refused: bool,
}

impl Wide {
    const fn new() -> Self {
        Self {
            unsettled: Vec::new(),
            refused: false,
        }
    }

    /// Notes the refusal `e` of the shell of `b`.
    fn note(&mut self, b: &Brep, e: &SolidError) -> Result<()> {
        if let Some(Reason::Offset(OffsetFailure::NotCertified { face, .. })) =
            e.failure().map(|f| &f.reason)
        {
            let of = b.clone_standing_for_self_keeping_definitions()?;
            self.unsettled.push((of, *face));
        }
        Ok(())
    }

    /// Whether a wide feature may stay solid in the wall `wall`, after the refusals noted.
    fn allowed(&mut self, k: &Kernel, wall: f64) -> Result<bool> {
        while !self.refused {
            let Some((b, face)) = self.unsettled.pop() else {
                return Ok(true);
            };
            self.refused = match inset_face_folds(k, &b, face, wall) {
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                folds => !folds.unwrap_or(false),
            };
        }
        Ok(false)
    }
}

/// What an inward shell by `wall` does with a dome's inset ([`dome_void`]).
#[derive(Debug, Clone, Copy)]
enum DomeInset {
    /// The inset ball misses the inset of every plane the dome stands on: it is a void of its
    /// own, `radius` about `centre` (solidcraft#22788's ruling).
    Void { centre: Point3, radius: f64 },
    /// It touches one of them at `at`: the two voids would meet at one point.
    Touches { at: Point3 },
}

/// Not upstream (solidcraft#22788, the band from half a dome's radius up to it): the inset by
/// `wall` of face `f` where `f` is a dome, a sphere's outward face standing only on planes,
/// and its inset ball (radius r - wall, about the sphere's centre) misses or touches the
/// inset of each of those planes. Decided exactly from the definitions: the ball's centre
/// against each inset plane, within the body's tolerance for a touch. `None` for any other
/// face, for a ball that crosses a plane's inset (it then runs into the main cavity, as the
/// shell builds today), and for one whose wall proof fails.
///
/// The wall proof (the ball is at least `wall` from every face of the body): it is the dome's
/// own inset, so exactly `wall` from the dome; each plane the dome stands on meets the
/// sphere only along the dome's rim, the circle bounding the dome's footprint, and lies
/// outside that footprint, so every point of it is at least r from the centre; every other
/// face is proved at least r from the centre by a certified lower bound
/// ([`face_distance_lower_bound`]).
fn dome_void(k: &Kernel, b: &Brep, f: FaceId, wall: f64) -> Result<Option<DomeInset>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let SurfaceKind::Sphere(sphere) = surface.kind() else {
        return Ok(None);
    };
    if sphere.inside_out() {
        return Ok(None);
    }
    let r = sphere.radius();
    let inner = r - wall;
    if inner.is_nan() || inner <= 0.0 {
        return Ok(None);
    }
    let centre = sphere.base.position().origin();
    let tol = b.tolerance();
    let mut feet: Vec<FaceId> = Vec::new();
    let mut touch = None;
    for e in face_edges(b, f)? {
        for g in edge::faces(b, e, None)? {
            if g == f || feet.contains(&g) {
                continue;
            }
            let Some(p) = plane(b, g)? else {
                return Ok(None);
            };
            // the inset plane lies `wall` inside along -normal: the centre's distance from it
            let s = (centre - p.origin).dot(p.normal) + wall;
            if s.abs() < inner - tol {
                return Ok(None);
            }
            if s.abs() <= inner + tol {
                touch = Some(centre - p.normal * (inner * s.signum()));
            }
            feet.push(g);
        }
    }
    if feet.is_empty() {
        return Ok(None);
    }
    for g in b.faces().ids().collect::<Vec<_>>() {
        if g == f || feet.contains(&g) {
            continue;
        }
        let clear = match face_distance_lower_bound(k, b, g, centre, r) {
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(None),
            Ok(d) => d,
        };
        if clear < r {
            return Ok(None);
        }
    }
    Ok(Some(match touch {
        Some(at) => DomeInset::Touches { at },
        None => DomeInset::Void {
            centre,
            radius: inner,
        },
    }))
}

/// The domes of `b` whose inset by `wall` is a void of their own or touches the main cavity
/// ([`dome_void`]), each with its face.
fn domes(k: &Kernel, b: &Brep, wall: f64) -> Result<Vec<(FaceId, DomeInset)>> {
    let mut found = Vec::new();
    for f in b.faces().ids().collect::<Vec<_>>() {
        if let Some(d) = dome_void(k, b, f, wall)? {
            found.push((f, d));
        }
    }
    Ok(found)
}

/// How far apart two stored unit axes may turn and still count as parallel for
/// [`crossing_bosses`]: the rounding of a unit vector's components, nothing more.
const AXIS_PARALLEL: f64 = 1e-12;

/// Not upstream (solidcraft#18284): the narrowest pair of crossing bosses of `b` whose insets
/// by `wall` miss each other, as the first boss's face and the wall every thinner one of which
/// keeps them crossing, `(r_a + r_b - d) / 2` (at that wall itself they only touch, so it is
/// refused too: [`OffsetFailure::BossInsetsPart`]).
///
/// Two bosses qualify where their side faces, each on a cylinder with material inside it
/// ([`boss_cylinder`]), share an edge that is reflex (neither tangent nor convex, as
/// [`feature_from`] reads an edge), their axes are parallel ([`AXIS_PARALLEL`]) and `d` apart,
/// and the cylinders cross (`|r_a - r_b| < d < r_a + r_b`). The edge is a line where the two
/// sides cross, and its offset is where the two inset cylinders, of radii `r_a - wall` and
/// `r_b - wall` on the same axes, meet. With `(r_a - wall) + (r_b - wall) <= d` they miss each
/// other, or touch along one line only, read within the body's tolerance for a touch as
/// [`dome_void`] reads one (`d` is a computed length: at the limit itself it can come out a
/// rounding under the exact distance, which would leave the insets crossing by that rounding
/// alone): the edge has no offset to mate, the mitred offset this kernel makes cannot be built,
/// and the hollow it should give changes topology there (the void splits under the bosses'
/// shared top), which the offset does not do. Insets that cross by more than the tolerance
/// (`wall < (r_a + r_b - d - tolerance) / 2`) are left to the offset; so is a pair with an
/// inset of no radius, which is the inset's collapse.
///
/// Read only after a closed shell has been refused ([`shell_brep`]), the bosses' own hollows too
/// ([`shell_with_parted_columns`]): it names the cause of a refusal, it never refuses a shell
/// that builds. A query that fails counts as no such pair.
fn crossing_bosses(k: &Kernel, b: &Brep, wall: f64) -> Result<Option<(FaceId, f64)>> {
    match crossing_bosses_of(k, b, wall) {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
        found => found,
    }
}

/// [`crossing_bosses`], any failure of a query its own.
fn crossing_bosses_of(k: &Kernel, b: &Brep, wall: f64) -> Result<Option<(FaceId, f64)>> {
    if !(wall.is_finite() && wall > 0.0) {
        return Ok(None);
    }
    let mut bosses = Vec::new();
    for f in b.faces().ids().collect::<Vec<_>>() {
        if let Some(c) = boss_cylinder(k, b, f)? {
            bosses.push((f, c));
        }
    }
    if bosses.len() < 2 {
        return Ok(None);
    }
    let tol = b.tolerance();
    // the convexity queries step off the edge on the faces, so they read a private copy
    let mut probe = b.clone_standing_for_self()?;
    let mut found: Option<(FaceId, f64)> = None;
    for &(fa, (oa, za, ra)) in &bosses {
        let outer = crate::topology::face::p2::outer_faceuse(&probe, fa)?;
        for e in face_edges(&probe, fa)? {
            let faces = edge::faces(&probe, e, None)?;
            let [x, y] = faces.as_slice() else {
                continue;
            };
            let fb = if *x == fa { *y } else { *x };
            // each pair once, from its first face
            if fb <= fa {
                continue;
            }
            let Some(&(_, (ob, zb, rb))) = bosses.iter().find(|(g, _)| *g == fb) else {
                continue;
            };
            if za.cross(zb).length() > AXIS_PARALLEL {
                continue;
            }
            let apart = ob - oa;
            let d = (apart - za * za.dot(apart)).length();
            let (ia, ib) = (ra - wall, rb - wall);
            let cross = d > (ra - rb).abs() && d < ra + rb;
            // insets that cross by no more than the tolerance only touch
            if !(cross && ia > 0.0 && ib > 0.0) || ia + ib > d + tol {
                continue;
            }
            let mut on_a = None;
            for u in edge::edgeuses(&probe, e, None, None)? {
                if eu1::face(&probe, u)? == Some(fa) && eu1::faceuse(&probe, u)? == outer {
                    on_a = Some(u);
                }
            }
            let Some(eu) = on_a else {
                continue;
            };
            if eu2::is_tangent_sector(k, &mut probe, eu, TANGENT_DEG, false, true)?
                || eu2::is_convex_radial_sector(k, &mut probe, eu, 5, false, TANGENT_DEG)?
            {
                continue;
            }
            let largest = (ra + rb - d) / 2.0;
            match found {
                Some((_, l)) if l <= largest => {}
                _ => found = Some((fa, largest)),
            }
        }
    }
    Ok(found)
}

/// Face `f`'s cylinder, as its origin, unit axis and radius, where `f` lies on a cylinder with
/// the material inside it (a boss's side: its outward normal points away from the axis);
/// `None` for any other face, a hole's side among them.
pub(super) fn boss_cylinder(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
) -> Result<Option<(Point3, Vec3, f64)>> {
    Ok(oriented_cylinder(k, b, f)?
        .and_then(|(o, axis, r, outward)| outward.then_some((o, axis, r))))
}

/// Cylinder origin, unit axis, radius and whether the material is inside the cylinder.
pub(super) fn oriented_cylinder(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
) -> Result<Option<(Point3, Vec3, f64, bool)>> {
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use crate::nurbs::knots::Side;
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let SurfaceKind::Cone(c) = surface.kind() else {
        return Ok(None);
    };
    if !c.is_cylinder() {
        return Ok(None);
    }
    let pos = c.rev().position();
    let Ok(axis) = pos.z_axis().unitize() else {
        return Ok(None);
    };
    let (origin, radius) = (pos.origin(), c.base_radius());
    if !(radius.is_finite() && radius > 0.0) {
        return Ok(None);
    }
    let Some(fu) = crate::topology::face::p2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let uv = b.face(f)?.uv_domain.evaluate(0.5, 0.5);
    let at = surface.evaluate_point(k, uv)?;
    let normal = surface.evaluate_normal(k, uv, Side::Left, Side::Left)?;
    let normal = if b.faceuse(fu)?.orientation == OrientType::Same {
        normal
    } else {
        normal * -1.0
    };
    let from_axis = at - origin;
    let radial = from_axis - axis * axis.dot(from_axis);
    Ok(Some((origin, axis, radius, normal.dot(radial) > 0.0)))
}

/// A set of faces reached across a feature's own edges ([`feature_from`]).
pub(super) struct Reached {
    /// The faces, in id order.
    pub(super) faces: Vec<FaceId>,
    /// Whether an edge the walk did not cross is tangent: the set runs on smoothly into a
    /// face beside it (a round), instead of standing on it at a crease.
    pub(super) tangent_rim: bool,
}

/// Whether one of `faces` lies on a plane.
fn on_a_plane(b: &Brep, faces: &[FaceId]) -> Result<bool> {
    for &g in faces {
        if plane(b, g)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The faces reached from `seed` across convex edges, and across concave edges between two
/// faces neither of which is a plane (a modelled thread's flank meets its root there),
/// `None` when that is every face of `b` (no feature: the seed's neighbours are the whole
/// body). The face a feature stands on is a plane ([`take_off`] caps its footprint with
/// one), and the edges between them are concave, so the walk never crosses into it.
pub(super) fn feature_from(k: &Kernel, b: &mut Brep, seed: FaceId) -> Result<Option<Reached>> {
    let all = b.faces().ids().count();
    let mut found: BTreeSet<FaceId> = BTreeSet::from([seed]);
    let mut tangent_rim = false;
    let mut todo = vec![seed];
    while let Some(f) = todo.pop() {
        let outer = crate::topology::face::p2::outer_faceuse(b, f)?;
        for e in face_edges(b, f)? {
            let faces = edge::faces(b, e, None)?;
            // the use of the edge on `f`'s face use that faces out of the material
            let mut on_f = None;
            for u in edge::edgeuses(b, e, None, None)? {
                let Some(fu) = eu1::faceuse(b, u)? else {
                    continue;
                };
                if eu1::face(b, u)? == Some(f) && Some(fu) == outer {
                    on_f = Some(u);
                }
            }
            let Some(eu) = on_f else {
                continue;
            };
            // a seam or a tangent edge is not crossed, nor a concave one at a plane
            if faces.len() != 2 || faces.first() == faces.get(1) {
                continue;
            }
            if eu2::is_tangent_sector(k, b, eu, TANGENT_DEG, false, true)? {
                tangent_rim = true;
                continue;
            }
            if !eu2::is_convex_radial_sector(k, b, eu, 5, false, TANGENT_DEG)?
                && on_a_plane(b, &faces)?
            {
                continue;
            }
            for g in edge::faces(b, e, None)? {
                if found.insert(g) {
                    todo.push(g);
                }
            }
        }
        if found.len() >= all {
            return Ok(None);
        }
    }
    Ok(Some(Reached {
        faces: found.into_iter().collect(),
        tangent_rim,
    }))
}

/// The face `faces` stand on, and the edges between them: the one face of the rest of `b`
/// that every edge between `faces` and the rest lies on, in an inner loop of it (the
/// feature's foot is a hole in that face). `None` when the edges reach two faces of the
/// rest, any outer loop, or none at all.
fn foot(b: &Brep, faces: &[FaceId]) -> Result<Option<(FaceId, Vec<EdgeId>)>> {
    footprint(b, faces, None)
}

/// On a periodic wall a closed footprint can interrupt the seam, making
/// its edges part of the outer loop. The caller must check the rim closes.
fn footprint(
    b: &Brep,
    faces: &[FaceId],
    periodic: Option<FaceId>,
) -> Result<Option<(FaceId, Vec<EdgeId>)>> {
    let mut on = None;
    let mut edges = Vec::new();
    for &f in faces {
        for e in face_edges(b, f)? {
            for u in edge::edgeuses(b, e, None, None)? {
                let Some(g) = eu1::face(b, u)? else {
                    continue;
                };
                if faces.contains(&g) {
                    continue;
                }
                if on.is_some_and(|on| on != g) {
                    return Ok(None);
                }
                on = Some(g);
                let Some(l) = eu1::loopuse(b, u)?
                    .map(|lu| loopuse::loop_(b, lu))
                    .transpose()?
                    .flatten()
                else {
                    return Ok(None);
                };
                if periodic != Some(g) && loopuse::is_outer_loop(b, l)? {
                    return Ok(None);
                }
                if !edges.contains(&e) {
                    edges.push(e);
                }
            }
        }
    }
    Ok(on.map(|on| (on, edges)))
}

/// The directions a slab is tried in round a feature whose foot, the edges `edges`, lies in the
/// plane of normal `n`: the axes and the chords of the edges, each laid in the plane, and each
/// square to those in the plane.
pub(in crate::offset) fn slab_directions(b: &Brep, n: Vec3, edges: &[EdgeId]) -> Result<Vec<Vec3>> {
    let mut chords = vec![
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
    ];
    for &e in edges {
        if let (Some(v0), Some(v1)) = edge::start_end_vertices(b, e)? {
            chords.push(vertex::point(b, v1)? - vertex::point(b, v0)?);
        }
    }
    let mut directions: Vec<Vec3> = Vec::new();
    for chord in chords {
        // the chord laid in the plane, and the direction square to it there
        let Some((_, along)) = (chord - n * n.dot(chord)).length_and_unit() else {
            continue;
        };
        for direction in [
            Some(along),
            n.cross(along).length_and_unit().map(|(_, u)| u),
        ] {
            let Some(direction) = direction else {
                continue;
            };
            // a direction and its opposite bound the same slabs
            let known = directions
                .iter()
                .any(|d| d.dot(direction).abs() >= 1.0 - 1e-12);
            if !known && directions.len() < MAX_DIRECTIONS {
                directions.push(direction);
            }
        }
    }
    Ok(directions)
}

/// Whether `faces` (a set [`feature_from`] reached, more than half of `b`'s) provably hold no
/// cavity of `wall`: their foot is a hole in one planar face of the rest ([`foot`]), each of
/// their faces lies beyond that face's plane ([`beyond_shoulder`]), and all of them lie
/// between two planes square to it at most twice the wall apart ([`within_width`]). From a
/// point of the feature, the segment parallel to the foot's plane across the slab is no
/// longer than the wall and stays off that plane, so it leaves the feature through one of the
/// body's own faces, not the cap: every point of the feature is within the wall of the body's
/// outside. The slab's directions tried are the axes and the chords of the foot's edges, each
/// laid in the plane, and each square to those in the plane. Upright bosses are measured by
/// their cylinders first ([`upright_bosses_within`]).
fn thin_on_a_planar_foot(k: &Kernel, b: &Brep, faces: &[FaceId], wall: f64) -> Result<bool> {
    let Some((on, edges)) = foot(b, faces)? else {
        return Ok(false);
    };
    let Some(stands_on) = plane(b, on)? else {
        return Ok(false);
    };
    if !beyond_shoulder(k, b, faces, stands_on)? {
        return Ok(false);
    }
    let n = stands_on.normal;
    if upright_bosses_within(k, b, faces, n, 2.0 * wall)? {
        return Ok(true);
    }
    let directions = slab_directions(b, n, &edges)?;
    within_width(k, b, faces, &directions, 2.0 * wall)
}

/// Whether `faces` are the sides and ends of round bosses standing along `n` that all lie
/// between two planes along `n` at most `width` apart (solidcraft#18284). Each face is a
/// cylinder with the material inside it ([`boss_cylinder`]) and its axis along `n`
/// ([`AXIS_PARALLEL`]), or a plane bounded only by such cylinders of `faces`, which therefore
/// lies where they do. Across a direction square to `n` a cylinder reaches its radius either
/// side of its axis, so this measures it exactly, where its control hull ([`within_width`])
/// reaches past it. The directions tried are those square to the line between two of the axes,
/// [`MAX_DIRECTIONS`] at most: bosses in a row are narrowest there, no wider than the widest of
/// them.
fn upright_bosses_within(
    k: &Kernel,
    b: &Brep,
    faces: &[FaceId],
    n: Vec3,
    width: f64,
) -> Result<bool> {
    let mut bosses: Vec<(FaceId, Point3, f64)> = Vec::new();
    let mut ends = Vec::new();
    for &f in faces {
        if plane(b, f)?.is_some() {
            ends.push(f);
            continue;
        }
        let Some((origin, axis, radius)) = boss_cylinder(k, b, f)? else {
            return Ok(false);
        };
        if axis.cross(n).length() > AXIS_PARALLEL {
            return Ok(false);
        }
        bosses.push((f, origin, radius));
    }
    for f in ends {
        for e in face_edges(b, f)? {
            for g in edge::faces(b, e, None)? {
                if g != f && !bosses.iter().any(|(side, ..)| *side == g) {
                    return Ok(false);
                }
            }
        }
    }
    let tolerance = b.tolerance();
    let mut tried = 0;
    for (i, (_, one, _)) in bosses.iter().enumerate() {
        for (_, other, _) in bosses.iter().skip(i + 1) {
            let apart = *other - *one;
            let Some((_, across)) = n.cross(apart).length_and_unit() else {
                continue;
            };
            if tried == MAX_DIRECTIONS {
                return Ok(false);
            }
            tried += 1;
            k.check_cancelled("offset::thin_features::upright_bosses_within")?;
            let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
            for (_, origin, radius) in &bosses {
                let at = across.dot(*origin - *one);
                low = low.min(at - radius);
                high = high.max(at + radius);
            }
            if high - low <= width + tolerance {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// [`thin_on_a_planar_foot`], a failure of the certificate (not a cancellation, nor an
/// unported step) read as not shown.
fn proved_thin(k: &Kernel, b: &Brep, faces: &[FaceId], wall: f64) -> Result<bool> {
    match thin_on_a_planar_foot(k, b, faces, wall) {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(false),
        ok => ok,
    }
}

/// The features of `b`: each set of faces reached from a face across its own edges
/// ([`feature_from`]), at most half of them or shown narrower than twice `wall` by an exact
/// certificate ([`thin_on_a_planar_foot`]), smallest first, each once. A single face is one
/// only where it stands on its neighbours at creases (a dome, not a round).
fn features(k: &Kernel, b: &Brep, wall: f64) -> Result<Vec<Vec<FaceId>>> {
    // a measurement copy: it reads the topology and tangency of the body and its faces are
    // only grouped, never built from, so its surfaces' definitions are not needed
    let mut probe = b.clone_standing_for_self()?;
    let mut seen: BTreeSet<FaceId> = BTreeSet::new();
    let mut found = Vec::new();
    for f in b.faces().ids().collect::<Vec<_>>() {
        if seen.contains(&f) {
            continue;
        }
        let Some(reached) = feature_from(k, &mut probe, f)? else {
            seen.insert(f);
            continue;
        };
        let faces = reached.faces;
        seen.extend(faces.iter().copied());
        if faces.len() < 2 && reached.tangent_rim {
            continue;
        }
        // a feature is the smaller part, at most half the faces, or one shown thin
        if 2 * faces.len() <= b.faces().ids().count() || proved_thin(k, b, &faces, wall)? {
            found.push(faces);
        }
    }
    found.sort_by_key(Vec::len);
    Ok(found)
}

/// The features of `b` ([`features`]) in the steps they are taken off in, each step followed
/// by a shell of what is left: first, together, every feature one of whose faces' inset by
/// `wall` collapses ([`inset_face_collapses`]: a pin or boss whose side the wall shrinks onto
/// its axis), since each such feature left on is refused again, and its collapse is refused
/// only once every face's offset and mitre is built (solidcore#3353: seven Ø4 bosses on a drum
/// of 120 holes took eight shells, seven of them refused, before the one that builds; now
/// two); then each other feature on its own, smallest first. A feature of a single face
/// ([`features`]) is taken only where its inset collapses: a dome inset by less than its
/// radius keeps an offset (the smaller sphere), and what the shell is then is not the hollow
/// of the body without it.
fn steps(k: &Kernel, b: &Brep, wall: f64) -> Result<Vec<Vec<Vec<FaceId>>>> {
    let mut collapsing: Vec<Vec<FaceId>> = Vec::new();
    let mut others: Vec<Vec<FaceId>> = Vec::new();
    for faces in features(k, b, wall)? {
        let mut collapses = false;
        for &f in &faces {
            match inset_face_collapses(k, b, f, wall) {
                Ok(true) => {
                    collapses = true;
                    break;
                }
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok(false) | Err(_) => {}
            }
        }
        let dome = match faces.as_slice() {
            [f] if !collapses => matches!(dome_void(k, b, *f, wall)?, Some(DomeInset::Void { .. })),
            _ => false,
        };
        if collapses || dome {
            collapsing.push(faces);
        } else if faces.len() >= 2 {
            others.push(faces);
        }
    }
    let mut steps = Vec::new();
    if !collapsing.is_empty() {
        steps.push(collapsing);
    }
    steps.extend(others.into_iter().map(|f| vec![f]));
    Ok(steps)
}

/// The outline of the feature of `faces` on the face `on` parted from what it touches there.
///
/// Two bosses that touch, or overlap by so little that the boolean made one vertex of it, have
/// one hole in `on` between them, whose loop runs round one footprint and then the other,
/// through that vertex twice. That hole is no outline of either: closed as it is, it covers
/// both. It is cut at the vertex into the feature's own loop and the rest, and the vertex
/// split in two, where one side of the touch is bounded by the feature's faces alone and the
/// other by none of them. The body is the same point set. Whether the hole was cut or a vertex
/// split.
fn part_from_neighbours(k: &Kernel, b: &mut Brep, on: FaceId, faces: &[FaceId]) -> Result<bool> {
    let own = |side: &[FaceId]| side.iter().filter(|f| faces.contains(f)).count();
    let loops = face_loop_count(b, on)?;
    let split = split_kept_face_pinches(k, b, &[on], &mut |_, _, _, [one, other]| {
        Ok((own(one) == one.len() && own(other) == 0)
            || (own(other) == other.len() && own(one) == 0))
    })?;
    // a loop may be cut and its vertex still be left whole
    let parted = !split.is_empty() || face_loop_count(b, on)? != loops;
    if parted {
        b.refresh_cached_topology();
    }
    Ok(parted)
}

/// How many loops bound the face `f` of `b`.
fn face_loop_count(b: &Brep, f: FaceId) -> Result<usize> {
    match b.face(f)?.faceuse {
        Some(fu) => Ok(eu1::faceuse_loopuses(b, fu, false, None)?.len()),
        None => Ok(0),
    }
}

/// A feature [`take_off`] took off a body.
struct TakenOff {
    /// The body without the feature, closed by a planar cap on the footprint.
    base: Brep,
    /// The feature, closed by the same cap.
    feature: Brep,
    /// Where the wall under the footprint is then thicker than asked, if it is
    /// ([`thicker_under_a_cap`]).
    thick: Option<ThickWall>,
    /// Whether the feature touched a neighbour ([`part_from_neighbours`]).
    parted: bool,
}

/// A cylinder consumed by the wall with a closed attachment on its side.
/// The rim may be split at the seam. The two planes it crosses must extend to their shared
/// edge. No single planar cap can fill that footprint.
fn across_edge(k: &Kernel, b: &Brep, faces: &[FaceId], wall: f64) -> Result<bool> {
    for &f in faces {
        if !boss_cylinder(k, b, f)?.is_some_and(|(_, _, r)| r <= wall) {
            continue;
        }
        let rest: Vec<_> = b.faces().ids().filter(|g| !faces.contains(g)).collect();
        let Some((support, rim)) = footprint(b, &rest, Some(f))? else {
            continue;
        };
        if support != f {
            continue;
        }
        return Ok(super::shell_seams::rim_planes(b, f, rim)?.is_some());
    }
    Ok(false)
}

/// `b` with `faces` taken off as a feature: the base and the feature, each closed by a planar
/// cap on the footprint. `None` when it does not come off, when the feature does not come off
/// as a closed solid (the wall room test is for one, so such a feature shows no room and the
/// search goes on to the next candidate), or has room for a cavity of `wall`. The room is
/// not looked for where the certificate shows there is none ([`proved_thin`]). A thicker wall is
/// not asked of a dome whose inset is a `void` of its own, which the shell cuts out
/// ([`dome_void`]).
fn take_off(
    k: &mut Kernel,
    b: &Brep,
    faces: &[FaceId],
    wall: f64,
    void: bool,
    open: &[FaceId],
) -> Result<Option<TakenOff>> {
    let Some((base, mut feature, capped, parted)) = separate(k, b, faces, wall)? else {
        return Ok(None);
    };
    // a feature shown narrower than two walls holds no cavity, so none is looked for: over a
    // modelled thread's winding faces the search took a minute and a half (solidcraft#29710)
    if proved_thin(k, b, faces, wall)? {
        return Ok(Some(TakenOff {
            base,
            feature,
            thick: None,
            parted,
        }));
    }
    // a feature with room for a cavity is not one the wall fills
    Ok(match feature_wall_room(k, &mut feature, &[], wall)? {
        WallRoom::NotShown { .. } => {
            let thick = if void {
                None
            } else {
                thicker_under_a_cap(k, b, faces, &capped, &caps(b, &capped, faces), open, wall)?
            };
            Some(TakenOff {
                base,
                feature,
                thick,
                parted,
            })
        }
        _ => None,
    })
}

/// `b` with `faces` taken off: the base with the rims of its caps taken out
/// ([`remove_cap_rims`]), the feature, the base as it was capped, and whether the feature touched
/// a neighbour ([`part_from_neighbours`]). `None` when they do not come off, or not as a closed
/// solid.
fn separate(
    k: &mut Kernel,
    b: &Brep,
    faces: &[FaceId],
    wall: f64,
) -> Result<Option<(Brep, Brep, Brep, bool)>> {
    // the footprint capped with its plane (the module's claim holds over a planar one only):
    // where it is a hole in one planar face, that face's own plane, since a plane fitted to the
    // hole's edges can lie too far off the face for the cap's rim to come out; over any other
    // footprint there is no one face to take it from, and the plane is fitted; a cylinder across
    // an edge has the planes on both sides of it extended instead
    let on_plane = match foot(b, faces)? {
        Some((on, _)) if plane(b, on)?.is_some() => Some(on),
        _ => None,
    };
    let [for_base, for_feature] = if on_plane.is_some() || across_edge(k, b, faces, wall)? {
        [
            RebuildBrepType::ExtendSurface,
            RebuildBrepType::FromOtherBrep,
        ]
    } else {
        [RebuildBrepType::PlanarCap, RebuildBrepType::PlanarCap]
    };
    // the base is shelled and the feature joined back, so both keep the faces' definitions
    let mut base = b.clone_standing_for_self_keeping_definitions()?;
    let parted = match on_plane {
        Some(on) => part_from_neighbours(k, &mut base, on, faces)?,
        None => false,
    };
    let mut feature = match defeature_and_rebuild(k, &mut base, faces, for_base, for_feature) {
        Ok(Some(feature)) => feature,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        _ => return Ok(None),
    };
    base.refresh_cached_topology();
    feature.refresh_cached_topology();
    let capped = base.clone_standing_for_self_keeping_definitions()?;
    remove_cap_rims(k, b, &mut base, faces)?;
    // a feature that does not come off as a closed solid has no wall room to show (the room
    // test needs one), so it is not one taken off; the search goes on to the next candidate
    Ok(is_manifold_solid(&feature)?.then_some((base, feature, capped, parted)))
}

/// The caps of `base` (`b` with the feature `faces` taken off): its faces that `b` did not
/// have, and those whose id was a feature face's.
fn caps(b: &Brep, base: &Brep, faces: &[FaceId]) -> Vec<FaceId> {
    let had: BTreeSet<FaceId> = b.faces().ids().collect();
    base.faces()
        .ids()
        .filter(|f| !had.contains(f) || faces.contains(f))
        .collect()
}

/// `base` (`b` with the feature `faces` taken off by [`take_off`]) with the rims of its caps
/// taken out where a cap and the face beside it lie on one surface, so that face runs on
/// across the footprint (module docs; [`caps`]). A rim stays where taking it out would grow a tolerance
/// (`remove_topological_joins`), and `base` stays as it was where the removal is refused.
///
/// # Errors
///
/// A cancellation, or an unported step, of the removal.
pub(super) fn remove_cap_rims(
    k: &mut Kernel,
    b: &Brep,
    base: &mut Brep,
    faces: &[FaceId],
) -> Result<()> {
    let caps = caps(b, base, faces);
    let supports: Vec<FaceId> = base.faces().ids().filter(|f| !caps.contains(f)).collect();
    if caps.is_empty() {
        return Ok(());
    }
    let saved = base.snapshot()?;
    match remove_patch_rims(k, base, &supports, &caps) {
        Ok(()) => {}
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => base.restore(saved),
    }
    base.refresh_cached_topology();
    Ok(())
}

/// Whether the feature `faces` of `b` has no part in the opening of a shell that leaves `open`
/// open: none of its faces is open, and none of them shares an edge with an open face (module
/// docs).
pub(super) fn clear_of(b: &Brep, faces: &[FaceId], open: &[FaceId]) -> Result<bool> {
    if open.is_empty() {
        return Ok(true);
    }
    for &f in faces {
        if open.contains(&f) {
            return Ok(false);
        }
        for e in face_edges(b, f)? {
            if edge::faces(b, e, None)?.iter().any(|g| open.contains(g)) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The shell of `b` (`options`, inward: a negative distance) with its faces `open` left open,
/// whose offset was refused for a feature narrower than twice the wall
/// ([`refused_for_a_thin_feature`]): each such feature taken off, what is left shelled, and
/// the features joined back on, solid (module docs). `None` when a feature cannot be taken
/// off, has a part in the opening or has room for a cavity, one leaves a wall thicker than asked
/// and `refused` is not a refusal that allows it ([`Wide`]) or a face is open (0.69.0 took no
/// feature off an open shell), more than [`MAX_FEATURES`] are refused, the shell of what
/// is left is refused for another reason, a join fails, or a feature not proved that narrow
/// stands on a body with a thin tab level with one of its sides ([`has_one_sided_tab`]): the
/// caller's refusal stands.
/// `refused` is that refusal, `None` where the shell was not tried. With the shell, the walls
/// left thicker than asked.
///
/// # Errors
///
/// A cancellation, or an unported step, of any call made.
fn shell_taking_off_thin_features(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
    refused: Option<&SolidError>,
) -> Result<Option<(Brep, ShellNotes)>> {
    match taking_off(k, b, options, open, refused) {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
        ok => ok,
    }
}

/// [`shell_taking_off_thin_features`], any failure of a step its own.
fn taking_off(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
    refused: Option<&SolidError>,
) -> Result<Option<(Brep, ShellNotes)>> {
    let wall = -options.offset.distance;
    let usable = wall.is_finite() && wall > 0.0 && options.create_offset_solid;
    if !usable {
        return Ok(None);
    }
    let passes = |r: Result<Option<Brep>>| -> Result<Option<Brep>> {
        match r {
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(None),
            ok => ok,
        }
    };
    // the body each feature is taken off and shelled, so its definitions are kept
    let mut current = b.clone_standing_for_self_keeping_definitions()?;
    let mut taken: Vec<Brep> = Vec::new();
    let mut voids: Vec<(Point3, f64)> = Vec::new();
    let mut thick: Vec<ThickWall> = Vec::new();
    let mut parted = false;
    // whether a feature came off that no certificate shows narrower than two walls
    let mut unproved = false;
    let mut wide = Wide::new();
    if let Some(e) = refused {
        wide.note(b, e)?;
    }
    for step in steps(k, b, wall)? {
        let mut took = false;
        for faces in step {
            if !clear_of(&current, &faces, open)? {
                continue;
            }
            if taken.len() >= MAX_FEATURES {
                return Ok(None);
            }
            let void = match faces.as_slice() {
                [f] => match dome_void(k, &current, *f, wall)? {
                    Some(DomeInset::Void { centre, radius }) => Some((centre, radius)),
                    _ => None,
                },
                _ => None,
            };
            let Some(off) = take_off(k, &current, &faces, wall, void.is_some(), open)? else {
                continue;
            };
            if off.thick.is_some() && !(open.is_empty() && wide.allowed(k, wall)?) {
                continue;
            }
            // [`Wide`] keeps the parts 0.69.0 made, and it refused every feature that had to be
            // parted from its neighbour: none comes off beside a wall left thicker than asked
            if (parted || off.parted) && (off.thick.is_some() || !thick.is_empty()) {
                continue;
            }
            parted |= off.parted;
            unproved |= off.thick.is_some() || !proved_thin(k, &current, &faces, wall)?;
            thick.extend(off.thick);
            voids.extend(void);
            taken.push(off.feature);
            current = off.base;
            took = true;
        }
        if !took {
            continue;
        }
        // (solidcraft#38443) A tab level with a side of the body used to refuse the shell of what
        // is left, whatever else had come off. Now that it builds, a wider feature taken off
        // beside such a tab would stay solid where the body's hollow reaches into it.
        if unproved && has_one_sided_tab(k, &current, wall)? {
            return Ok(None);
        }
        match shell_brep_simple_reporting(k, &current, options, open) {
            Ok(shelled) => {
                let mut result = shelled.shell;
                for f in taken {
                    let Some(joined) = passes(boolean_union(k, result, f).map(Some))? else {
                        return Ok(None);
                    };
                    result = joined;
                }
                for &(centre, radius) in &voids {
                    let ball = create_sphere(k, centre, radius)?;
                    let Some(cut) = passes(boolean_difference(k, result, ball).map(Some))? else {
                        return Ok(None);
                    };
                    result = cut;
                }
                result.refresh_cached_topology();
                let notes = ShellNotes {
                    walls: thick,
                    // (an open shell may have a round whose inside is left sharp)
                    sharp_inside: shelled.sharp_inside,
                };
                return Ok(Some((result, notes)));
            }
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(e) if refused_for_a_thin_feature(&e) => {
                wide.note(&current, &e)?;
                // a wide feature is off already, and this refusal does not allow one
                if !thick.is_empty() && !wide.allowed(k, wall)? {
                    return Ok(None);
                }
            }
            Err(_) => return Ok(None),
        }
    }
    Ok(None)
}

/// Round bosses that overlap in a row, standing on one plane
/// ([`parted_row`]), each by a wall at which it holds a hollow of its own.
struct PartedRow {
    /// Their faces: the tops and the sides.
    faces: Vec<FaceId>,
    /// The hollow of each boss wider than two walls: a cylinder on this frame, whose origin lies
    /// in the hollow under the boss, of this radius and height.
    columns: Vec<(Axis2Placement, f64, f64)>,
}

/// The pieces a boss's column is cut into under its foot, each held clear of the other faces
/// by a ball about it ([`clear_under`]).
const CLEAR_PIECES: u32 = 4;

/// Whether the cylinder of `radius` about `n` that runs `depth` down from `foot` provably meets
/// no face of `others`: a plane is measured exactly, any other face by a certified lower bound
/// of its distance from the middle of each of [`CLEAR_PIECES`] pieces of the axis.
fn clear_under(
    k: &Kernel,
    b: &Brep,
    others: &[FaceId],
    (foot, n): (Point3, Vec3),
    radius: f64,
    depth: f64,
) -> Result<bool> {
    let half = depth / (2.0 * f64::from(CLEAR_PIECES));
    let reach = crate::math::det::hypot(radius, half);
    for &g in others {
        if let Some(p) = plane(b, g)? {
            let lean = p.normal.dot(n);
            // (the sine by the cross product: from the cosine it is lost under 1e-8)
            let wide = radius * p.normal.cross(n).length();
            let from = p.normal.dot(foot - p.origin);
            let to = from - depth * lean;
            if from.max(to) <= -wide || from.min(to) >= wide {
                continue;
            }
        }
        for i in 0..CLEAR_PIECES {
            let at = foot - n * (half * f64::from(2 * i + 1));
            if face_distance_lower_bound(k, b, g, at, reach)? < reach {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// A round boss of a row ([`parted_row`]): the point of its axis at the height of the row's first
/// top, its radius, and its own top's height over that point.
#[derive(Clone, Copy)]
struct RoundBoss {
    axis: Point3,
    radius: f64,
    top: f64,
}

/// A level edge between a boss's side and a plane: the boss's circle, the edge's middle and ends,
/// all at the height of the row's first top, and its own height over that.
struct LevelArc {
    centre: Point3,
    radius: f64,
    middle: Point3,
    ends: [Point3; 2],
    height: f64,
}

/// The faces reached from the plane `first` of upright round bosses that run into each other
/// ([`reach_bosses`]).
struct BossRow {
    faces: Vec<FaceId>,
    bosses: Vec<RoundBoss>,
    arcs: Vec<LevelArc>,
}

/// The tops and sides of the bosses reached from the top `first` (on the plane `lid`): from a top
/// each side beside it, from a side ([`boss_cylinder`], its axis square to `lid`) the sides
/// beside it and the plane it ends at, the highest level one. `None` for a top beside another
/// kind of face, or for more than [`MAX_FEATURES`] bosses.
fn reach_bosses(k: &Kernel, b: &Brep, first: FaceId, lid: Plane) -> Result<Option<BossRow>> {
    let n = lid.normal;
    let tol = b.tolerance();
    let up = |p: Point3| n.dot(p - lid.origin);
    let level = |p: Plane| p.normal.cross(n).length() <= AXIS_PARALLEL && p.normal.dot(n) > 0.0;
    let mut found = BossRow {
        faces: vec![first],
        bosses: Vec::new(),
        arcs: Vec::new(),
    };
    let mut todo = vec![first];
    while let Some(f) = todo.pop() {
        let mut beside = Vec::new();
        for e in face_edges(b, f)? {
            for g in edge::faces(b, e, None)? {
                if g != f {
                    beside.push((e, g));
                }
            }
        }
        if plane(b, f)?.is_some() {
            for (_, g) in beside {
                if boss_cylinder(k, b, g)?.is_none() {
                    return Ok(None);
                }
                if !found.faces.contains(&g) {
                    found.faces.push(g);
                    todo.push(g);
                }
            }
            continue;
        }
        let Some((origin, axis, radius)) = boss_cylinder(k, b, f)? else {
            return Ok(None);
        };
        if axis.cross(n).length() > AXIS_PARALLEL {
            return Ok(None);
        }
        let centre = origin - n * up(origin);
        let mut tops: Vec<(FaceId, f64)> = Vec::new();
        for (e, g) in beside {
            if boss_cylinder(k, b, g)?.is_some() {
                if !found.faces.contains(&g) {
                    found.faces.push(g);
                    todo.push(g);
                }
                continue;
            }
            let Some(p) = plane(b, g)?.filter(|&p| level(p)) else {
                return Ok(None);
            };
            let height = up(p.origin);
            tops.push((g, height));
            let rec = b.edge(e)?;
            let (Some(curve), (Some(v0), Some(v1))) =
                (rec.curve.as_ref(), edge::start_end_vertices(b, e)?)
            else {
                return Ok(None);
            };
            let laid = |p: Point3| p - n * up(p);
            found.arcs.push(LevelArc {
                centre,
                radius,
                middle: laid(curve.evaluate_point(k, rec.interval.evaluate(0.5))?),
                ends: [laid(vertex::point(b, v0)?), laid(vertex::point(b, v1)?)],
                height,
            });
        }
        let top = tops.iter().map(|t| t.1).fold(f64::NEG_INFINITY, f64::max);
        for (g, height) in tops {
            if height >= top - tol && !found.faces.contains(&g) {
                found.faces.push(g);
                todo.push(g);
            }
        }
        // (a boss cut by two others has more sides than one)
        match found
            .bosses
            .iter_mut()
            .find(|o| (o.axis - centre).length() <= tol && (o.radius - radius).abs() <= tol)
        {
            Some(same) => same.top = same.top.max(top),
            None => found.bosses.push(RoundBoss {
                axis: centre,
                radius,
                top,
            }),
        }
        if found.bosses.len() > MAX_FEATURES {
            return Ok(None);
        }
    }
    Ok(Some(found))
}

impl LevelArc {
    /// How near this arc comes to `axis` at its height: at the circle's point towards the axis,
    /// where that is on the arc (on the middle's side of the chord; any point of a whole
    /// circle), or at an end.
    fn nearest(&self, axis: Point3, n: Vec3) -> f64 {
        let [one, two] = self.ends;
        let ends = (one - axis).length().min((two - axis).length());
        let Some((_, towards)) = (axis - self.centre).length_and_unit() else {
            return ends.min(self.radius);
        };
        let point = self.centre + towards * self.radius;
        let across = n.cross(two - one);
        if across.dot(point - one) * across.dot(self.middle - one) >= 0.0 {
            ends.min((point - axis).length())
        } else {
            ends
        }
    }
}

/// Not upstream (solidcraft#18284): the row of round bosses with the top `top`, where the wall
/// `wall` parts their insets. The hollow of the body is then that of the body without them and,
/// in each boss of radius `r` above the wall, a column of radius `r - wall` on its axis, up to
/// the wall under its top: the insets of the bosses' cylinders, which a thinner wall leaves
/// crossing, just no longer meet. Decided from the definitions, `None` unless all of this holds:
///
/// - the bosses' faces are planes square to the axes, facing up, and sides with the material
///   inside them ([`reach_bosses`]), and they stand on a hole of one such plane ([`foot`]);
/// - each boss's whole cylinder is material: no arc of a side below its top comes nearer to its
///   axis than its radius ([`LevelArc::nearest`]). A side's section at any height lies over its
///   level edges at or below it, and no face looks down, so what is material just under a boss's
///   top is material all the way to the foot;
/// - there are at most [`MAX_FEATURES`] bosses, and they form a row or a tree: one crossing pair
///   fewer than bosses. In a ring, the middle between them can be deeper than the wall in no
///   boss's column;
/// - the insets of every crossing pair miss each other by more than the body's tolerance
///   (touching along a line, they would make no solid);
/// - under each foot, down to where its column starts and a wall further, no other face of the
///   body comes within the boss's radius of its axis ([`clear_under`]), and the body has no
///   void. So every point of a column is at least the wall from every face: above the plane it
///   has the boss's own wall round it, and beside the hole the plane is a radius away.
fn parted_row(k: &Kernel, b: &Brep, top: FaceId, wall: f64) -> Result<Option<PartedRow>> {
    let Some(lid) = plane(b, top)? else {
        return Ok(None);
    };
    let n = lid.normal;
    let tol = b.tolerance();
    let Some(BossRow {
        faces,
        bosses,
        arcs,
    }) = reach_bosses(k, b, top, lid)?
    else {
        return Ok(None);
    };
    // (a solid without a void has two regions, itself and the space around it)
    let ([one, two, ..], 2) = (bosses.as_slice(), regions(b, None)?.len()) else {
        return Ok(None);
    };
    let along = (two.axis - one.axis).unitize()?;
    let Some((on, _)) = foot(b, &faces)? else {
        return Ok(None);
    };
    let Some(floor) = plane(b, on)? else {
        return Ok(None);
    };
    let ground = n.dot(floor.origin - lid.origin);
    if bosses.iter().any(|o| o.top - ground <= tol)
        || bosses.iter().any(|o| {
            arcs.iter()
                .any(|a| a.height < o.top - tol && a.nearest(o.axis, n) < o.radius - tol)
        })
    {
        return Ok(None);
    }
    let mut crossings = 0;
    for (i, one) in bosses.iter().enumerate() {
        for other in bosses.iter().skip(i + 1) {
            let (ra, rb, d) = (one.radius, other.radius, (other.axis - one.axis).length());
            if d <= (ra - rb).abs() + tol {
                return Ok(None);
            }
            if d >= ra + rb {
                continue;
            }
            crossings += 1;
            if (ra - wall).max(0.0) + (rb - wall).max(0.0) >= d - tol {
                return Ok(None);
            }
        }
    }
    if crossings + 1 != bosses.len() {
        return Ok(None);
    }
    let others: Vec<FaceId> = b
        .faces()
        .ids()
        .filter(|f| *f != on && !faces.contains(f))
        .collect();
    // the column starts this far inside the hollow of the body without the bosses
    let below = wall / 4.0;
    let mut columns = Vec::new();
    for o in &bosses {
        if o.radius - wall <= tol {
            continue;
        }
        let base = o.axis + n * ground;
        if !clear_under(k, b, &others, (base, n), o.radius, 2.0 * wall + below)? {
            return Ok(None);
        }
        let frame = Axis2Placement::new(base - n * (wall + below), along, n.cross(along));
        columns.push((frame, o.radius - wall, o.top - ground + below));
    }
    Ok((!columns.is_empty()).then_some(PartedRow { faces, columns }))
}

/// Not upstream (solidcraft#18284): the shell of `b` (`options`, inward) with its faces `open`
/// left open, where the wall parts the insets of bosses that overlap in a row
/// ([`parted_row`]): each such row clear of the opening taken off, what is left shelled, the
/// rows joined back on, solid, and each boss's own column cut out of them. The offset keeps each
/// face's loops, so it cannot make one: a shared top would become a disc for each boss. `None`
/// where `b` is no manifold solid (two bosses that touch along a line outside the others make it
/// none), there is no such row, a step does not build, or a column's cut leaves more than its
/// side and its end (it then started outside the hollow): the caller's refusal stands.
///
/// # Errors
///
/// A cancellation, or an unported step, of any call made.
fn shell_with_parted_columns(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
) -> Result<Option<(Brep, ShellNotes)>> {
    let wall = -options.offset.distance;
    if !(wall.is_finite() && wall > 0.0 && options.create_offset_solid) {
        return Ok(None);
    }
    if !is_manifold_solid(b)? {
        return Ok(None);
    }
    let mut rows: Vec<PartedRow> = Vec::new();
    for top in b.faces().ids().collect::<Vec<_>>() {
        k.check_cancelled("offset::thin_features::shell_with_parted_columns")?;
        if rows.iter().any(|row| row.faces.contains(&top)) {
            continue;
        }
        let Some(row) = parted_row(k, b, top, wall).or_else(not_built)? else {
            continue;
        };
        if clear_of(b, &row.faces, open)? {
            rows.push(row);
        }
    }
    if rows.is_empty() {
        return Ok(None);
    }
    hollow_rows(k, b, &rows, options, open).or_else(not_built)
}

/// A failure read as nothing built, but for a cancellation or an unported step.
fn not_built<T>(e: SolidError) -> Result<Option<T>> {
    if e.is_unported_or_cancelled() {
        Err(e)
    } else {
        Ok(None)
    }
}

/// [`shell_with_parted_columns`] of the rows found, each proved in `b` as it came, any failure
/// of a step its own.
fn hollow_rows(
    k: &mut Kernel,
    b: &Brep,
    rows: &[PartedRow],
    options: ShellOptions,
    open: &[FaceId],
) -> Result<Option<(Brep, ShellNotes)>> {
    let wall = -options.offset.distance;
    let mut base = b.clone_standing_for_self_keeping_definitions()?;
    let mut taken = Vec::new();
    for row in rows {
        let Some((left, bosses, _, _)) = separate(k, &base, &row.faces, wall)? else {
            return Ok(None);
        };
        base = left;
        taken.push(bosses);
    }
    let (mut result, notes) = shell_but_for_parted_rows(k, &base, options, open)?;
    for bosses in taken {
        result = boolean_union(k, result, bosses)?;
    }
    for (frame, radius, height) in rows.iter().flat_map(|row| &row.columns) {
        let had = result.faces().ids().count();
        let mut column = create_cylinder_on(k, frame, *radius, *height)?;
        at_tolerance(&mut column, b.tolerance())?;
        result = boolean_difference(k, result, column)?;
        if result.faces().ids().count() != had + 2 {
            return Ok(None);
        }
    }
    result.refresh_cached_topology();
    Ok(is_manifold_solid(&result)?.then_some((result, notes)))
}

/// The cylinder `column` just made at the default tolerance, at the tolerance `tol` of the body
/// it is cut out of. Its edges lie on its faces to rounding, so a finer one covers them too.
fn at_tolerance(column: &mut Brep, tol: f64) -> Result<()> {
    column.set_tolerance(tol);
    for f in column.faces().ids().collect::<Vec<_>>() {
        face_set_tolerance(column, f, tol, false, false)?;
    }
    for e in column.edges().ids().collect::<Vec<_>>() {
        edge::set_tolerance(column, e, tol, false, false)?;
    }
    for v in column.vertices().ids().collect::<Vec<_>>() {
        vertex::set_tolerance(column, v, tol, false, false)?;
    }
    Ok(())
}

/// `SmApiShellBrepFull` ([`shell_brep_simple_reporting`]) and, for an inward shell refused for a feature narrower than twice the wall ([`refused_for_a_thin_feature`]),
/// [`shell_taking_off_thin_features`]: the shell every caller makes, so that each gets the
/// same hollow. The first refusal stands where the second way builds nothing.
///
/// # Errors
///
/// Those of [`shell_brep_simple_reporting`]; a cancellation or an unported step of the second way.
pub fn shell_brep(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
) -> Result<Brep> {
    shell_brep_noted(k, b, options, open).map(|(made, _)| made)
}

/// The body of `made` and its notes: no wall of it is thicker than asked.
fn only_sharp_corners(made: SimpleShell) -> (Brep, ShellNotes) {
    let notes = ShellNotes {
        sharp_inside: made.sharp_inside,
        ..ShellNotes::default()
    };
    (made.shell, notes)
}

/// [`shell_brep`], with what it made otherwise than asked ([`ShellNotes`]).
///
/// Only a feature whose faces were not moved in is told. Where every face is moved in by the
/// wall, the body is deeper than the wall from the outside behind an edge at which two faces
/// meet inwards, as in the notch between two overlapping bosses, whether their hollows still meet
/// or the wall parts them ([`parted_row`]): that is the shell asked for.
///
/// Where flat faces of a closed `b` side by side lie less than half a degree apart and the shell is
/// refused, or gives a body that fails the validity check, it is made again with those taken for
/// the corners they are ([`finer_tangency`], solidcraft#37984), and kept only if it passes the check.
///
/// # Errors
///
/// Those of [`shell_brep`].
pub fn shell_brep_noted(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
) -> Result<(Brep, ShellNotes)> {
    let first = shell_with_parted_rows(k, b, options, open);
    // (an offset whose walls touch is refused as an unported case: that is tried again too)
    if first.as_ref().is_err_and(SolidError::is_cancelled) {
        return first;
    }
    // (a sheet given a wall is no shell: its caller has its own ways where this one is refused)
    if asked(is_closed_manifold(b))? != Some(true) {
        return first;
    }
    let Some(finer) = asked(finer_tangency(b))?.flatten() else {
        return first;
    };
    if let Ok((made, _)) = &first {
        // (where the check can't be made, the shell stays as it is)
        if stands(k, made)? != Some(false) {
            return first;
        }
    }
    let before = k.smooth_angle.set(Some(finer));
    let again = shell_with_parted_rows(k, b, options, open);
    k.smooth_angle.set(before);
    match again {
        Err(e) if e.is_cancelled() => Err(e),
        Ok(made) if stands(k, &made.0)? == Some(true) => Ok(made),
        _ => first,
    }
}

/// Whether `made` passes the validity check; `None` where the check can't be made.
///
/// # Errors
///
/// A cancellation.
fn stands(k: &mut Kernel, made: &Brep) -> Result<Option<bool>> {
    let Some(mut copy) = asked(made.clone_standing_for_self())? else {
        return Ok(None);
    };
    let checked = asked(standing(k, &mut copy))?;
    Ok(checked.map(|s| s.check.failures().next().is_none()))
}

/// The answer to a question about a shell whose result stands without it: `None` where it can't be
/// answered, for a step not ported too.
///
/// # Errors
///
/// A cancellation, and a preparation request.
fn asked<T>(answer: Result<T>) -> Result<Option<T>> {
    match answer {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_cancelled() || matches!(e, SolidError::PreparationRequired { .. }) => Err(e),
        Err(_) => Ok(None),
    }
}

/// [`shell_brep_noted`]'s one try, with faces counted as smooth as the kernel says.
fn shell_with_parted_rows(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
) -> Result<(Brep, ShellNotes)> {
    let wall = -options.offset.distance;
    let inward = options.offset.distance < 0.0;
    let refused = match shell_but_for_parted_rows(k, b, options, open) {
        Ok(mut made) => {
            // (solidcraft#18284) one that the check refuses for an edge joined across the gap that
            // the wall leaves between two bosses' insets
            if inward && tolerance_too_wide(k, &mut made.0)? {
                if let Some(parted) = shell_with_parted_columns(k, b, options, open)? {
                    return Ok(parted);
                }
            }
            return Ok(made);
        }
        Err(e) => e,
    };
    let voids_touch = matches!(
        refused.failure().map(|f| &f.reason),
        Some(Reason::Offset(OffsetFailure::ShellVoidsTouch { .. }))
    );
    if voids_touch {
        return Err(refused);
    }
    // (solidcraft#18284) bosses that overlap in a row, whose insets the wall parts, each get a
    // hollow of their own
    if inward && !refused.is_unported_or_cancelled() {
        if let Some(made) = shell_with_parted_columns(k, b, options, open)? {
            return Ok(made);
        }
    }
    // (solidcraft#18284) a refusal where two crossing bosses' insets miss each other names
    // that cause and the wall the shell must stay under, in place of what the unmated edge
    // left (a body that is not a manifold solid, or an unbridged gap); the shell is refused
    // either way
    if inward && open.is_empty() && !refused.is_unported_or_cancelled() {
        if let Some((face, below)) = crossing_bosses(k, b, wall)? {
            return Err(crate::error::Failure::new(
                "offset::thin_features::shell_brep",
                OffsetFailure::BossInsetsPart {
                    face,
                    distance: wall,
                    below,
                },
            )
            .into_error());
        }
    }
    Err(refused)
}

/// [`shell_with_parted_rows`] without the rows of [`shell_with_parted_columns`]. A failure that
/// refuses is the first one met.
fn shell_but_for_parted_rows(
    k: &mut Kernel,
    b: &Brep,
    options: ShellOptions,
    open: &[FaceId],
) -> Result<(Brep, ShellNotes)> {
    // (solidcraft#22788) a dome whose inset ball is a void of its own is decided up front from
    // the geometry: the shell's own construction keeps the dome's rim edge, which has no image
    // there, and refuses the body as no manifold solid
    let wall = -options.offset.distance;
    if wall > 0.0 && open.is_empty() && options.create_offset_solid {
        let found = domes(k, b, wall)?;
        if let Some(&(face, DomeInset::Touches { at })) = found
            .iter()
            .find(|(_, d)| matches!(d, DomeInset::Touches { .. }))
        {
            return Err(crate::error::Failure::new(
                "offset::thin_features::shell_brep",
                OffsetFailure::ShellVoidsTouch {
                    face,
                    at: [at.x, at.y, at.z],
                },
            )
            .into_error());
        }
        if !found.is_empty() {
            if let Some(made) = shell_taking_off_thin_features(k, b, options, open, None)? {
                return Ok(made);
            }
        }
    }
    let inward = options.offset.distance < 0.0;
    k.flat_rims.take();
    let first = shell_brep_simple_reporting(k, b, options, open);
    let flat = k.flat_rims.take();
    // (solidcraft#46115) a dome left open whose rim was cut off flat beside a hole or a cut
    if inward && flat {
        let now = first.as_ref().ok().map(|made| &made.shell);
        if let Some(made) = shell_keeping_the_dome(k, b, options, open, now)? {
            return Ok(only_sharp_corners(made));
        }
    }
    let refused = match first {
        Err(e) if inward && refused_for_a_thin_feature(&e) => {
            match shell_taking_off_thin_features(k, b, options, open, Some(&e))? {
                Some(made) => return Ok(made),
                None => e,
            }
        }
        Err(e) => e,
        Ok(made) => {
            // (solidcraft#42125) one with a boss over an edge left solid
            let whole = if inward {
                shell_hollowing_bosses(k, b, options, open, Some(&made.shell))?
            } else {
                None
            };
            return Ok(only_sharp_corners(whole.unwrap_or(made)));
        }
    };
    // (solidcraft#42125) a boss over an edge whose hollow is a void of its own
    if inward && !refused.is_unported_or_cancelled() {
        if let Some(made) = shell_hollowing_bosses(k, b, options, open, None)? {
            return Ok(only_sharp_corners(made));
        }
        // (solidcraft#22792) a round pocket that the wall breaks out through the outside. A
        // refusal that names how the offset's loops cross stands, as a hole through a flat side
        // that comes back out past the next one (solidcraft#37123)
        if !loops_cross(&refused) {
            if let Some(made) = shell_growing_pockets(k, b, options, open)? {
                return Ok(only_sharp_corners(made));
            }
        }
    }
    Err(refused)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Failure;
    use crate::kernel::UpstreamFixes;
    use crate::offset::offset_executive::OffsetOptions;
    use crate::primitive::api_primitives::{create_box, create_cylinder};

    /// An offset not certified either way sends the shell on to the feature taken off, as one
    /// that folds does (solidcraft#35632 answers the first where it answered the second); an
    /// offset refused for a cause no narrow feature has does not.
    #[test]
    fn an_offset_not_certified_counts_as_a_thin_feature() {
        let face = FaceId::from_index(0);
        let refused = |why| {
            refused_for_a_thin_feature(
                &Failure::new("offset::thin_features::tests", why).into_error(),
            )
        };
        let distance = -1.0;
        assert!(refused(OffsetFailure::NotCertified { face, distance }));
        assert!(refused(OffsetFailure::Folds {
            face,
            distance,
            largest: 0.5,
            at: None
        }));
        assert!(!refused(OffsetFailure::ShellVoidsTouch {
            face,
            at: [0.0; 3]
        }));
    }

    /// A plane leaning 1e-9 from square to a cylinder of radius 1e6 comes 1e-3 nearer at its
    /// rim than on its axis, so 5e-4 of room on the axis is none. The cosine of that angle
    /// rounds to 1: the lean is read from the cross product.
    #[test]
    fn a_plane_a_hair_from_square_to_a_wide_column_is_not_clear_of_it() {
        let mut k = Kernel::default();
        let side = 4e6;
        let low = Point3::new(-side / 2.0, -side / 2.0, -side);
        let b = create_box(&mut k, low, side, side, side).unwrap();
        let up = Vec3::new(0.0, 0.0, 1.0);
        let top: Vec<FaceId> = b
            .faces()
            .ids()
            .filter(|&f| plane(&b, f).unwrap().unwrap().normal.dot(up) > 0.5)
            .collect();
        assert_eq!(top.len(), 1);
        let clear = |n: Vec3, room: f64| {
            let foot = Point3::new(0.0, 0.0, -room);
            clear_under(&k, &b, &top, (foot, n), 1e6, 10.0).unwrap()
        };
        assert!(clear(up, 5e-4));
        let leaning = Vec3::new(1e-9, 0.0, 1.0).unitize().unwrap();
        assert!(!clear(leaning, 5e-4));
        assert!(clear(leaning, 2e-3));
    }

    /// Two bosses that cross, r 8 and 15 apart, get their hollows at a wall of 3 (insets r 5). With
    /// a third that only touches one of them along a line (5 + 8 = 13 apart), the body has four
    /// faces at that line and is no manifold solid: no hollow is cut.
    #[test]
    fn a_boss_that_only_touches_the_row_leaves_it_without_hollows() {
        let mut k = Kernel {
            fixes: UpstreamFixes::all(),
            ..Kernel::default()
        };
        let mut b = create_box(&mut k, Point3::new(-50.0, -50.0, 0.0), 100.0, 100.0, 50.0).unwrap();
        let options = ShellOptions {
            offset: OffsetOptions {
                distance: -3.0,
                extend_convex_edges: true,
                merge_results: true,
            },
            create_offset_solid: true,
            merge_sheet_side_walls: true,
        };
        for (x, r, hollows) in [
            (10.0, 8.0, None),
            (-5.0, 8.0, Some(true)),
            (-18.0, 5.0, Some(false)),
        ] {
            let boss = create_cylinder(&mut k, Point3::new(x, 0.0, 50.0), r, 20.0).unwrap();
            b = boolean_union(&mut k, b, boss).unwrap();
            if let Some(hollows) = hollows {
                assert_eq!(is_manifold_solid(&b).unwrap(), hollows);
                let made = shell_with_parted_columns(&mut k, &b, options, &[]).unwrap();
                assert_eq!(made.is_some(), hollows, "{x}");
            }
        }
    }

    /// The hollows cut into a parted row take the body's tolerance: with the body at 1e-6, no
    /// face, edge or vertex of the shell is left at the 1e-5 a new cylinder has.
    #[test]
    fn the_columns_of_a_parted_row_are_cut_at_the_bodys_tolerance() {
        let mut k = Kernel {
            fixes: UpstreamFixes::all(),
            ..Kernel::default()
        };
        let mut b = create_box(&mut k, Point3::new(-50.0, -50.0, 0.0), 100.0, 100.0, 50.0).unwrap();
        for y in [-9.0, 9.0] {
            let boss = create_cylinder(&mut k, Point3::new(20.0, y, 50.0), 10.0, 20.0).unwrap();
            b = boolean_union(&mut k, b, boss).unwrap();
        }
        let options = ShellOptions {
            offset: OffsetOptions {
                distance: -2.0,
                extend_convex_edges: true,
                merge_results: true,
            },
            create_offset_solid: true,
            merge_sheet_side_walls: true,
        };
        at_tolerance(&mut b, 1e-6).unwrap();
        let made = shell_brep(&mut k, &b, options, &[]).unwrap();
        let faces = made.faces().ids().map(|f| made.face(f).unwrap().tolerance);
        let edges = made.edges().ids().map(|e| made.edge(e).unwrap().tolerance);
        let vertices = made
            .vertices()
            .ids()
            .map(|v| made.vertex(v).unwrap().tolerance);
        let widest = faces
            .chain(edges)
            .chain(vertices)
            .fold(made.tolerance(), f64::max);
        assert!(widest < 2e-6, "{widest}");
    }
}
