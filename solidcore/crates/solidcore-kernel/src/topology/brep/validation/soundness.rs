//! (not upstream) A body's soundness: its check at `SM_LEVEL_2`, and for a closed body,
//! whether it is a manifold solid of positive volume. The local operation measures its
//! input's [`standing`] (the check with the body's own owner naming, and the manifold
//! test) and its result's, and the result's [`volume_sign`] only to test it is positive
//! ([`crate::topology::brep::local_operation::local_operation`]); the goldens soundness
//! probe (`goldens::soundness`) measures result bodies with [`soundness`] (the geometry's
//! recorded owners).

use std::collections::BTreeMap;

use crate::error::{EntityRef, Result};
use crate::geom::attribute::ObjectKey;
use crate::geom::object::ObjectRef;
use crate::geom::tol;
use crate::kernel::Kernel;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::vertexuse as tvu;
use crate::topology::Brep;

use super::assert_valid::{check_brep_with_keys, BrepCheck, CheckLevel};
use crate::mass::enclosure::VolumeSign;

/// What [`soundness`] measured of one body.
#[derive(Debug, Clone)]
pub struct Soundness {
    /// The check at [`CheckLevel::Level2`], its geometry's owners taken as the geometry
    /// records them.
    pub check: BrepCheck,
    /// Whether the body is a manifold solid ([`crate::topology::brep::is_manifold_solid`]).
    pub manifold: bool,
    /// Its volume's sign, when it is a manifold solid ([`volume_sign`]).
    pub volume: Option<VolumeSign>,
    /// Whether the body has no face: a solid offset to nothing (#2092), which is an
    /// answer, not a defect.
    pub empty: bool,
}

impl Soundness {
    /// Whether the body is sound as the result of an operation on an input that was a
    /// manifold solid (`input_solid`) or not: the check is clean, and the body is a manifold
    /// solid whose volume is proved positive (an undecided sign is not), as it must be where
    /// the input was one; where the input was not, a body that is no manifold solid passes on
    /// its check alone (a sheet's offset is a sheet). A solid's offset that comes back as
    /// loose sheets is not sound (#13685); one that comes back with no face at all is: the
    /// solid offset to nothing (#2092), returned as an empty body by design.
    #[must_use]
    pub fn sound(&self, input_solid: bool) -> bool {
        let positive = matches!(self.volume, Some(VolumeSign::Positive(_)));
        self.check.is_valid()
            && if input_solid {
                self.empty || (self.manifold && positive)
            } else {
                !self.manifold || positive
            }
    }
}

/// What [`standing`] measured of one body: its check and whether it is a manifold solid,
/// not its volume.
#[derive(Debug, Clone)]
pub struct Standing {
    /// The check at [`CheckLevel::Level2`], its geometry's owners the identities the
    /// body's naming scheme names its entities by.
    pub check: BrepCheck,
    /// Whether the body is a manifold solid ([`crate::topology::brep::is_manifold_solid`]).
    pub manifold: bool,
}

/// Measures `b`: [`check_brep_with_keys`] at [`CheckLevel::Level2`], each geometry's owner
/// the identity the geometry records (an edge's curve's, a face's surface's, an edge use's
/// UV trim curve's; an edge use without a trim the identity the body names it by, which the
/// trim the check makes is owned under), then the manifold test and, for a manifold solid,
/// the volume. What is checked is the body's geometry, not a caller's naming of it (a
/// runner names a body's entities by identities of its own): the owner tests cannot fail.
/// [`standing`] checks the owners.
///
/// The check makes the UV trim curves and caches its evaluations need on `b`: measure a
/// private copy ([`Brep::clone_standing_for_self`]) to leave a body as it was.
///
/// # Errors
///
/// Those of the check, the manifold test and the volume.
pub fn soundness(k: &mut Kernel, b: &mut Brep) -> Result<Soundness> {
    let mut owners = BTreeMap::new();
    for (id, e) in b.edges().iter() {
        if let Some(o) = e.curve.as_ref().and_then(crate::curve::curve::Curve::owner) {
            owners.insert(EntityRef::Edge(id), o);
        }
    }
    for (id, f) in b.faces().iter() {
        if let Some(o) = f
            .surface
            .as_ref()
            .and_then(crate::surface::surface::Surface::owner)
        {
            owners.insert(EntityRef::Face(id), o);
        }
    }
    for (id, u) in b.edgeuses().iter() {
        let o = match u.uv_trim_curve.as_ref() {
            Some(trim) => trim.owner(),
            None => Some(b.owner_identity(EntityRef::Edgeuse(id))),
        };
        if let Some(o) = o {
            owners.insert(EntityRef::Edgeuse(id), o);
        }
    }
    let keys = |e: EntityRef| {
        owners.get(&e).copied().unwrap_or(ObjectRef {
            type_code: 0,
            key: ObjectKey(0),
        })
    };
    let check = check_brep_with_keys(k, b, CheckLevel::Level2, &keys)?;
    let manifold = crate::topology::brep::p2::is_manifold_solid(b)?;
    let empty = crate::topology::brep::p1::num_faces(b) == 0;
    let volume = if manifold {
        Some(volume_sign(k, b)?)
    } else {
        None
    };
    Ok(Soundness {
        check,
        manifold,
        volume,
        empty,
    })
}

/// Measures `b`'s standing: [`check_brep_with_keys`] at [`CheckLevel::Level2`], each
/// geometry's owner the identity `b`'s naming scheme names the entity by
/// ([`Brep::owner_identity`], as the operations that bind geometry set it), so a curve or
/// surface owned under another entity's identity fails the owner tests; then the manifold
/// test. Its volume is not measured ([`volume_sign`]).
///
/// As for [`soundness`], the check edits what it measures: measure a private copy.
///
/// # Errors
///
/// Those of the check and the manifold test.
pub fn standing(k: &mut Kernel, b: &mut Brep) -> Result<Standing> {
    // the B-rep is borrowed mutably by the check: its naming and recorded keys are copied
    let naming = b.naming();
    let recorded = b.geometry_owner_keys().clone();
    let keys =
        |e: EntityRef| crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e);
    let check = check_brep_with_keys(k, b, CheckLevel::Level2, &keys)?;
    let manifold = crate::topology::brep::p2::is_manifold_solid(b)?;
    Ok(Standing { check, manifold })
}

/// (not upstream, #37554) Covers each vertex of `b` that fails the check by rounding only:
/// a vertex/edge or vertex/face gap past half the vertex tolerance by no more than one
/// measure of it may differ from another
/// ([`tol::GAP_REMEASURE_ULPS`](crate::geom::tol::GAP_REMEASURE_ULPS)) grows the tolerance
/// to [`vertex_tol_covering_gap`](crate::geom::tol::vertex_tol_covering_gap) of that gap. A
/// tolerance set to exactly twice a gap fails like this when the check measures the gap a
/// few units longer. A vertex farther out is left as it is. Returns whether any grew.
///
/// The local operation's final gate asks this of a body it would otherwise refuse, so a
/// body that passes keeps its tolerances bit for bit.
///
/// # Errors
///
/// Those of the topology queries and the gap measurement; cancellation.
pub fn cover_rounding_gaps(k: &Kernel, b: &mut Brep) -> Result<bool> {
    let mut grew = false;
    for f in crate::topology::brep::p1::faces(b, None)? {
        k.check_cancelled("topology::brep::validation::soundness::cover_rounding_gaps")?;
        let Some(fu) = crate::topology::face::p2::upward_faceuse(b, f)? else {
            continue;
        };
        for eu in eu1::faceuse_edgeuses(b, fu, false, None)? {
            for side in [Some(eu), eu1::mate(b, eu)?].into_iter().flatten() {
                let Some(vu) = eu1::vertexuse(b, side)? else {
                    continue;
                };
                let Some(v) = tvu::vertex(b, vu)? else {
                    continue;
                };
                // measured afresh, as the check measures its private copy of the body
                let edge = tvu::vertex_edge_gap(k, b, vu, true)?.map(|g| g.gap_3d);
                let face = tvu::vertex_face_gap(k, b, vu, true)?.map(|g| g.gap_3d);
                for gap in [edge, face].into_iter().flatten() {
                    let (at, tolerance) = (b.vertex(v)?.point, b.vertex(v)?.tolerance);
                    // the check passes a gap up to half the tolerance; `rounding` is that
                    // half padded by the two measures' difference, doubled
                    let rounding = tol::vertex_tol_covering_gap(tolerance / 2.0, at);
                    if gap > tolerance / 2.0 && 2.0 * gap <= rounding {
                        let cover = tol::vertex_tol_covering_gap(gap, at);
                        crate::topology::vertex::set_tolerance(b, v, cover, true, true)?;
                        grew = true;
                    }
                }
            }
        }
    }
    Ok(grew)
}

/// (not upstream, #8916) Covers each vertex of `b` whose edges end inside its ball, but more
/// than half its tolerance from its point, which the check refuses. Vertices joined to one
/// keep the largest of their tolerances, each made to cover the ends of its own vertex's
/// edges, while the point is one of theirs: an edge that ended by another point can end up
/// to the whole tolerance from the point kept (a thread's crest moved in, where it runs out
/// through the rod's end: an end 1.1642e-5 mm out against half a tolerance of 1.1628e-5).
/// Such a vertex takes twice the farthest end's distance
/// ([`vertex::cover_merged_ends`](crate::topology::vertex)), so no more than twice its
/// tolerance, and only where its ball is proved to reach nothing it does not bound
/// ([`super::vertex_ball_reaches`]). An end outside the ball is a gap, and is left for the
/// check to find. Returns whether any vertex grew.
///
/// The local operation's final gate asks this of a body it would otherwise refuse, as it
/// asks [`cover_rounding_gaps`].
///
/// # Errors
///
/// Those of the topology queries and the clearance proof; cancellation.
pub fn cover_ends_inside_vertices(k: &Kernel, b: &mut Brep) -> Result<bool> {
    let mut grew = false;
    for v in crate::topology::brep::p1::vertices(b, None)? {
        k.check_cancelled("topology::brep::validation::soundness::cover_ends_inside_vertices")?;
        let before = b.vertex(v)?.tolerance;
        crate::topology::vertex::cover_merged_ends(k, b, v)?;
        if b.vertex(v)?.tolerance <= before {
            continue;
        }
        if super::vertex_ball_reaches(k, b, v)? {
            b.vertex_mut(v)?.tolerance = before;
        } else {
            grew = true;
        }
    }
    Ok(grew)
}

/// Whether an operation that held a manifold solid lost it: `Some(NotManifoldSolid)` when
/// the result is no manifold solid and the input was one. An input that was no solid is not
/// blamed on the operation. The one rule of the local operation's final gate
/// (`topology::brep::local_operation`, `refuse_unsound`) and of the finished offset's and
/// shell's (`offset::offset_executive::p2`, `offset_brep` and `shell_brep`).
///
/// The input is asked only when the result is no solid, so a sound result costs no second
/// scan of the input and an input that cannot be queried does not fail a sound result.
///
/// # Errors
///
/// Those of `input`.
pub fn lost_manifold(
    result_manifold: bool,
    input: impl FnOnce() -> Result<bool>,
) -> Result<Option<crate::error::offset::Unsoundness>> {
    if result_manifold || !input()? {
        return Ok(None);
    }
    Ok(Some(crate::error::offset::Unsoundness::NotManifoldSolid))
}

/// Whether a body an operation built has a face whose parameter domain has no area (a point,
/// or no width in u or v) or an edge whose parameter interval is empty: the domains and
/// intervals the body's record carries as they are ([`crate::topology::face::p2::uv_domain`],
/// [`crate::topology::edge::interval`]), which no valid record has (its validation asks each
/// to be an interval with `min < max`, `cad_values::brep::check_interval`; a plane's domain is
/// written with its ends in order, so only ends that coincide are empty there). Such a body
/// can be closed and manifold and still have no valid record: the check a shell's final gate
/// makes (`offset::offset_executive::p2`, solidcraft#35746), one pass over the faces and edges
/// that evaluates no geometry. The first face found is named by its surface kind; `None` when
/// every face and edge has its extent.
///
/// # Errors
///
/// [`crate::error::SolidError::NotFound`] for a dangling id.
pub fn empty_parameters(b: &Brep) -> Result<Option<crate::error::offset::Unsoundness>> {
    use crate::error::offset::Unsoundness;
    use crate::surface::surface::SurfaceKind;
    use crate::topology::face::p2 as face2;
    use std::cmp::Ordering;
    // not `lo < hi` (a NaN end included), as the record's validation asks
    let empty = |lo: f64, hi: f64| lo.partial_cmp(&hi) != Some(Ordering::Less);
    // a plane's domain goes to the record scaled and its ends put in order
    // (`surface::face_surface::record_face`): only ends that coincide (or a NaN) are empty
    let flat = |lo: f64, hi: f64| lo.partial_cmp(&hi).is_none_or(Ordering::is_eq);
    for f in crate::topology::brep::p1::faces(b, None)? {
        // a face without a surface has no record at all: the export says so
        let Some(s) = face2::surface(b, f)? else {
            continue;
        };
        let d = face2::uv_domain(b, f)?;
        let no_area = if matches!(s.kind(), SurfaceKind::Plane(_)) {
            flat(d.u_min(), d.u_max()) || flat(d.v_min(), d.v_max())
        } else {
            empty(d.u_min(), d.u_max()) || empty(d.v_min(), d.v_max())
        };
        if no_area {
            let surface = surface_noun(s);
            return Ok(Some(Unsoundness::FaceWithoutArea { surface }));
        }
    }
    for e in crate::topology::brep::p1::edges(b, None)? {
        let i = crate::topology::edge::interval(b, e)?;
        if empty(i.min(), i.max()) {
            return Ok(Some(Unsoundness::EdgeWithoutInterval));
        }
    }
    Ok(None)
}

/// A surface's kind in words, as a refusal names a face by it ([`empty_parameters`]).
fn surface_noun(s: &crate::surface::surface::Surface) -> &'static str {
    use crate::surface::surface::SurfaceKind;
    if s.procedural_blend().is_some() {
        return "round";
    }
    match s.kind() {
        SurfaceKind::Plane(_) => "plane",
        SurfaceKind::Cone(c) if c.is_cylinder_class() => "cylinder",
        SurfaceKind::Cone(_) => "cone",
        SurfaceKind::Sphere(_) | SurfaceKind::BallPatch(_) => "sphere",
        SurfaceKind::Torus(_) => "torus",
        SurfaceKind::SurfOfRevolution(_) => "surface of revolution",
        SurfaceKind::SurfOfExtrusion(_) => "surface of extrusion",
        SurfaceKind::OffsetSurface(_) => "offset surface",
        SurfaceKind::ProceduralBlend(_) => "round",
        SurfaceKind::BSpline(_)
        | SurfaceKind::CurveBounded(_)
        | SurfaceKind::Step(_)
        | SurfaceKind::SrfInVolume(_) => "spline surface",
    }
}

/// The sign of the manifold solid `b`'s volume, from its certified enclosure
/// ([`crate::mass::enclosure::volume_sign`]): positive or negative where the enclosure
/// proves it, undecided where it still holds 0 after its budget. A face whose net is
/// certified within ε > 0 of its definition is read on its net: the sign is the stored
/// body's (#3170 widens it by ε).
///
/// # Errors
///
/// Those of [`crate::mass::enclosure::volume_sign`].
pub fn volume_sign(k: &Kernel, b: &mut Brep) -> Result<VolumeSign> {
    crate::mass::enclosure::volume_sign(k, b)
}

#[cfg(test)]
mod tests {
    use super::{cover_ends_inside_vertices, empty_parameters};
    use crate::error::offset::Unsoundness;
    use crate::geom::extent1d::Extent1d;
    use crate::geom::extent2d::Extent2d;
    use crate::kernel::Kernel;
    use crate::primitive::api_primitives::create_box;
    use crate::topology::face::p2 as face2;
    use crate::Point3;

    /// A 10 mm box built by the kernel: every face and edge has its extent.
    fn unit_box() -> crate::topology::Brep {
        let mut k = Kernel::default();
        create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap()
    }

    /// The box with one vertex moved `off` along an edge and given the tolerance `tol`, every
    /// edge left where it was; the vertex and its tolerance after
    /// [`cover_ends_inside_vertices`], and what that answers.
    fn covered(off: f64, tol: f64) -> (f64, bool) {
        let mut b = unit_box();
        let v = crate::topology::brep::p1::vertices(&b, None).unwrap()[0];
        let at = b.vertex(v).unwrap().point;
        let into = if at.x < 5.0 { off } else { -off };
        let moved = b.vertex_mut(v).unwrap();
        moved.point.x += into;
        moved.tolerance = tol;
        let others = |b: &crate::topology::Brep| -> Vec<f64> {
            let all = crate::topology::brep::p1::vertices(b, None).unwrap();
            let rest = all.into_iter().filter(|&w| w != v);
            rest.map(|w| b.vertex(w).unwrap().tolerance).collect()
        };
        let before = others(&b);
        let grew = cover_ends_inside_vertices(&Kernel::default(), &mut b).unwrap();
        assert_eq!(others(&b), before);
        (b.vertex(v).unwrap().tolerance, grew)
    }

    /// solidcraft#8916: a vertex whose edges end inside its ball past half its tolerance takes
    /// twice their distance; one whose edges end within that half, outside the ball, or whose
    /// wider ball would reach a face it does not bound keeps the tolerance it has.
    #[test]
    fn a_vertex_covers_the_ends_inside_its_ball() {
        let (tol, grew) = covered(0.03, 0.05);
        assert!(grew && (0.06..0.06 * (1.0 + 1e-9)).contains(&tol), "{tol}");
        assert_eq!(covered(0.02, 0.05), (0.05, false));
        assert_eq!(covered(0.07, 0.05), (0.05, false));
        // (the ball of 8 round a point 6 from the far wall)
        assert_eq!(covered(4.0, 6.0), (6.0, false));
    }

    /// solidcraft#35746/#35926: the shell's final gate passes a sound box, names a face whose
    /// domain has shrunk to a point (by its surface's kind) and an edge whose interval is empty.
    #[test]
    fn empty_parameters_names_a_face_of_no_area_and_an_edge_without_interval() {
        let b = unit_box();
        assert_eq!(empty_parameters(&b).unwrap(), None);

        let mut b = unit_box();
        let f = crate::topology::brep::p1::faces(&b, None).unwrap()[0];
        let d = face2::uv_domain(&b, f).unwrap();
        let point = Extent2d::from_bounds(d.u_min(), d.v_min(), d.u_min(), d.v_min());
        face2::set_uv_domain(&mut b, f, &point).unwrap();
        assert_eq!(
            empty_parameters(&b).unwrap(),
            Some(Unsoundness::FaceWithoutArea { surface: "plane" })
        );

        let mut b = unit_box();
        let e = crate::topology::brep::p1::edges(&b, None).unwrap()[0];
        let i = crate::topology::edge::interval(&b, e).unwrap();
        crate::topology::edge::set_interval(&mut b, e, &Extent1d::from_min_max(i.min(), i.min()))
            .unwrap();
        assert_eq!(
            empty_parameters(&b).unwrap(),
            Some(Unsoundness::EdgeWithoutInterval)
        );
    }
}
