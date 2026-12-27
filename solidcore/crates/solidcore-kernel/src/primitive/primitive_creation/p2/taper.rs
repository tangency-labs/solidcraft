//! Tapered (drafted) extrusions of a chain of curves.
//!
//! Upstream: `source/SMLib/src/SmPrimitiveCreation.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`PrimitiveCreation::create_taper_extrude`] | `CreateTaperExtrude` |
//! | [`PrimitiveCreation::create_taper_extrude_with_refusal`] | `CreateTaperExtrude` (fork: `pOptRefusal`, `pOptRefusedCorner`) |
//!
//! Deviations: the input curves are consumed, as upstream on success. Upstream's
//! curve objects are shared between the split input list, the composite and the
//! ruled surfaces, which mutate them; here the composite owns its segments, the
//! ruled surface step edits their B-splines (`generators`), and the first two split
//! curves (whose intervals and rationality the sliver and weight tests read) are
//! found among the segments by their exact interval and end points. Duplicates are
//! removed before splitting, so that match is unique. A single split curve gives
//! an empty second interval where upstream reads past its array (UB-112). Offset
//! map attributes travel with their curves through the chain and gap steps by
//! their input indices, and sit in the access's attribute store on faces. An
//! analytic offset continues as its B-spline after its ruled surface is built.
//! Ignored statuses keep their outputs; the ones the fork wraps in `SER` are returned
//! (c8f6a31, WR-662). No recursion.
//! The surface intersection method checks the kernel's cancel token before each face of
//! its extraneous-face loop (#2756); results are unchanged. SolidCraft changes
//! (tangency-labs/smlib 54148db, e8f23e0, in `taper_walls`):
//! [`OffsetCornerType::CurveExtension`] and linear-extension corners of a profile of
//! lines and arcs (WR-521) build their walls exactly and may refuse a corner; the
//! refusal is a return value, not out-params. A profile that is one circle drafted
//! inward past its centre is its cone to the apex, with no far cap (#22149; upstream
//! offsets the circle past its centre and builds no closed solid).
//! A wall of the offset method whose generator rail is its generator refined onto the
//! offset's knots has the generator itself as its edge on the profile plane (#26829;
//! upstream's edge is the rail, 120 rational cubic spans per quarter of a drafted ellipse);
//! the face is otherwise made as `CreateFaceFromSurface` makes it.

use super::taper_walls::{
    circle_closing_at_apex, curvature_keeping_walls, has_corner, lines_and_arcs, ClosingPart,
    CornerRefusal, TaperCornerRefusal, WallClosing, WallsInput,
};
use super::{as_bspline, PrimitiveCreationAccess};
use crate::curve::composite_curve::{
    CompositeCurve, OffsetCornerType, OffsetDirection, OffsetMapAttribute, OffsetParams,
    OffsetPiece,
};
use crate::curve::curve::p3::{compute_crvs_normal, crvs_fix_gaps};
use crate::curve::curve::p4::fix_chain_curves_list;
use crate::curve::curve::p5::crvs_cleanup;
use crate::curve::curve::Curve;
use crate::error::primitive::PrimitiveFailure;
use crate::error::{Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::geom_utility::p2::ContinuityType;
use crate::geom::tol::ANG_TOL_DEG;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3, PI};
use crate::nurbs::b_spline_curve::p1::BSplineCurve;
use crate::primitive::primitive_creation::p1::PrimitiveCreation;
use crate::primitive::primitive_creation::p3::{
    ruled_wall_from_offset, OffsetRuleOptions, RuledWall,
};
use crate::surface::surface::Surface;
use crate::topology::{BrepId, RegionId};

const OP: &str = "primitive::primitive_creation::p2::taper";
const SURFACE_INTERSECTION_OP: &str =
    "primitive::primitive_creation::p2::taper::surface_intersection_method";

/// A defect ([`PrimitiveFailure::Defect`]) of an object the kernel built that is not
/// there, with the status `SM_ERR_NULL_POINTER` of the null pointer it replaces.
#[track_caller]
fn broken_link(why: &'static str) -> SolidError {
    Failure::new(OP, PrimitiveFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

// Why each step that fails here is the kernel's fault (`PrimitiveFailure::Defect`).

/// Why the first split curve is not there.
const NO_FIRST_SPLIT: &str = "the first split curve is not there, though the profile made a \
     composite curve of the split curves, and no curves make none";
/// Why a merged wall face has no offset map.
const FACE_NO_MAP: &str = "a face of the merged walls has no offset map, though each wall \
     face is given the map of the offset curve it is ruled from, and the merge carries the \
     faces' attributes";
/// Why an offset map's curve index is negative.
const MAP_INDEX_NEGATIVE: &str = "a wall face's offset map names a negative curve, though the \
     offset of the profile names each curve by its index among the composite's segments";
/// Why an offset map's curve is past the generators.
const MAP_PAST_GENERATORS: &str = "a wall face's offset map names a curve past the generators, \
     though the offset of the profile names each curve by its index among the composite's \
     segments, one generator each";

/// Whether two B-splines are the same split curve: equal natural intervals and end
/// points, bit for bit.
fn same_curve(a: &BSplineCurve, b: &BSplineCurve) -> bool {
    let (ia, ib) = (a.natural_interval(), b.natural_interval());
    if ia.min() != ib.min() || ia.max() != ib.max() {
        return false;
    }
    match (a.ends(), b.ends()) {
        (Ok(x), Ok(y)) => x.start == y.start && x.end == y.end,
        _ => false,
    }
}

/// The interval and rationality of split curve `slot`, read from its composite
/// segment (which the ruled surfaces may have changed) when it has one.
fn current_curve(
    split: &[BSplineCurve],
    links: [Option<usize>; 2],
    generators: &[BSplineCurve],
    slot: usize,
) -> Result<Option<(Extent1d, bool)>> {
    let linked = links
        .get(slot)
        .copied()
        .flatten()
        .and_then(|g| generators.get(g));
    match linked.or_else(|| split.get(slot)) {
        Some(curve) => Ok(Some((curve.natural_interval(), curve.is_rational()?))),
        None => Ok(None),
    }
}

/// Write the edited B-spline generators back into the composite's segments, in
/// place (the segment curves keep their owners).
fn sync_generators(composite: &mut CompositeCurve, generators: &[BSplineCurve]) {
    for (index, generator) in generators.iter().enumerate() {
        if let Some(curve) = composite.segment_b_spline_mut(index) {
            *curve = generator.clone();
        }
    }
}

/// One ruled surface between an offset curve and its generating curve
/// (`sm_CreateRuledSurfaceFromOffsetCurve`), with the split curves' current state.
fn ruled(
    k: &Kernel,
    offset_curve: &mut BSplineCurve,
    map: Option<OffsetMapAttribute>,
    state: &mut TaperState,
    options: OffsetRuleOptions,
) -> Result<RuledWall> {
    let first = current_curve(&state.split, state.links, &state.generators, 0)?;
    let second = current_curve(&state.split, state.links, &state.generators, 1)?;
    let (first_interval, first_rational) = first.ok_or_else(|| {
        SolidError::primitive(
            OP,
            PrimitiveFailure::Defect {
                why: NO_FIRST_SPLIT,
            },
        )
    })?;
    let second_interval = second.map_or_else(Extent1d::new, |(interval, _)| interval);
    ruled_wall_from_offset(
        k,
        offset_curve,
        map,
        &mut state.generators,
        [first_interval, second_interval],
        first_rational,
        &mut state.unmarried,
        &mut state.missing_faces,
        options,
    )
}

/// The side of a face's natural trim loop (`CreateNaturalUVTrimCurves` from the minimum `u`
/// side) at the surface's maximum `u`: a ruled wall's generator rail.
const MAX_U_SIDE: usize = 2;

/// The split curves and their marriage state, shared by both ruled-surface passes.
struct TaperState {
    /// `sCurves`: the input curves split at G1 discontinuities.
    split: Vec<BSplineCurve>,
    /// The composite segment of the first two split curves.
    links: [Option<usize>; 2],
    /// The composite's segment curves (`m_pParentCurve`), as the ruled surfaces edit them.
    generators: Vec<BSplineCurve>,
    /// `sUnMarriedCurves`: whether each split curve is still unpaired.
    unmarried: Vec<bool>,
    /// `bMissingFaces`.
    missing_faces: bool,
}

/// How a drafted extrusion matches the edges of walls that meet along exact seams (not
/// upstream, #32256).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeMatching {
    /// Within the tolerance itself: a far cap wider than the tolerance keeps its sides.
    Exact,
    /// Within twice the tolerance and more, as upstream matches any faces: the sides of a far
    /// cap narrower than that are taken for one another, and the cap closes to an edge or a
    /// point.
    Wide,
}

impl PrimitiveCreation {
    /// Extrude the chain of `curves` by `height` along `normal` with a draft of
    /// `draft_angle_deg` (`CreateTaperExtrude`): 0 is along the normal; only the sign
    /// picks the side (positive inward, negative outward) and the in-plane offset is
    /// `|height * tan(|draft_angle_deg|)|`, so 90 to 180 is not the outward taper the
    /// upstream parameter comment promises (`DOC-5`). A negative height puts the taper on
    /// the other side. The curves must form one chain; like the release C++, this does not
    /// check it. `end_caps` is 0 none, 1 at the curves, 2 at the offset end, 3 both.
    /// A zero `normal` is computed from the curves (and written back); a given one
    /// reverses the curves when they wind the other way. `corner` applies to outer
    /// corners. The result is shrunk, stitched and oriented into the target B-rep.
    ///
    /// # Errors
    ///
    /// A null pointer for no target region; `InvalidInput` for a curve that is not
    /// a B-spline; `SM_ERR` when the curves form no composite or the surface
    /// intersection fallback finds no offsets; those of the chaining, merge and
    /// topology steps that upstream does not ignore; `InvalidInput` for a corner
    /// refused under [`OffsetCornerType::CurveExtension`] or
    /// [`OffsetCornerType::LinearExtension`] (see
    /// [`Self::create_taper_extrude_with_refusal`]), and for a height within the B-rep's
    /// tolerance where those rules build the walls.
    pub fn create_taper_extrude(
        &mut self,
        a: &mut impl PrimitiveCreationAccess,
        brep: BrepId,
        curves: Vec<Curve>,
        height: f64,
        draft_angle_deg: f64,
        end_caps: i32,
        normal: &mut Vec3,
        corner: OffsetCornerType,
    ) -> Result<()> {
        match self.create_taper_extrude_with_refusal(
            a,
            brep,
            curves,
            height,
            draft_angle_deg,
            end_caps,
            normal,
            corner,
        )? {
            None => Ok(()),
            Some(_) => Err(SolidError::invalid_input(OP, "draft corner refused")),
        }
    }

    /// [`Self::create_taper_extrude`] reporting a refused corner: `Ok(Some(refusal))`
    /// is the fork's `SM_ERR_INVALID_INPUT` with `pOptRefusal` and
    /// `pOptRefusedCorner` set (SolidCraft change, tangency-labs/smlib 54148db): with
    /// [`OffsetCornerType::CurveExtension`], or linear-extension corners (WR-521), a
    /// profile of lines and circular arcs with a sharp corner gets walls that continue
    /// as themselves (or as their tangent planes) to meet along their exact seams, and
    /// a corner they cannot close is refused, the target left as it was.
    /// `CurveExtension` on a profile without a sharp corner is `LinearExtension`.
    ///
    /// # Errors
    ///
    /// As [`Self::create_taper_extrude`], except a refusal.
    pub fn create_taper_extrude_with_refusal(
        &mut self,
        a: &mut impl PrimitiveCreationAccess,
        brep: BrepId,
        curves: Vec<Curve>,
        height: f64,
        draft_angle_deg: f64,
        end_caps: i32,
        normal: &mut Vec3,
        corner: OffsetCornerType,
    ) -> Result<Option<CornerRefusal>> {
        self.create_taper_extrude_matching(
            a,
            brep,
            curves,
            height,
            draft_angle_deg,
            end_caps,
            normal,
            corner,
            EdgeMatching::Wide,
        )
    }

    /// [`Self::create_taper_extrude_with_refusal`] with the way the edges of exact walls are
    /// matched as an argument (not upstream, #32256). Profiles without exact walls (no sharp
    /// corner, or a rule that rounds or offsets it) are built the same either way.
    ///
    /// # Errors
    ///
    /// As [`Self::create_taper_extrude_with_refusal`].
    pub fn create_taper_extrude_matching(
        &mut self,
        a: &mut impl PrimitiveCreationAccess,
        brep: BrepId,
        curves: Vec<Curve>,
        height: f64,
        draft_angle_deg: f64,
        end_caps: i32,
        normal: &mut Vec3,
        corner: OffsetCornerType,
        matching: EdgeMatching,
    ) -> Result<Option<CornerRefusal>> {
        // init SmPrimitiveCreation memory
        self.init_entity_maps();
        if self.region().is_none() {
            return Err(SolidError::primitive(OP, PrimitiveFailure::NoRegion));
        }

        // make output temporary for now
        let scratch = a.new_brep(brep)?;
        // ready breps for modification (the result's flag is restored on exit)
        let editing = match a.set_editing(brep, true) {
            Ok(previous) => previous,
            Err(e) => {
                a.delete_brep(scratch);
                return Err(e);
            }
        };
        let result = taper(
            a,
            brep,
            scratch,
            curves,
            height,
            draft_angle_deg,
            end_caps,
            normal,
            corner,
            matching,
        );
        a.delete_brep(scratch);
        a.set_editing(brep, editing)?;
        result
    }
}

/// `CreateTaperExtrude` once its scratch B-rep exists.
fn taper(
    a: &mut impl PrimitiveCreationAccess,
    brep: BrepId,
    scratch: BrepId,
    curves: Vec<Curve>,
    height: f64,
    draft_angle_deg: f64,
    end_caps: i32,
    normal: &mut Vec3,
    corner: OffsetCornerType,
    matching: EdgeMatching,
) -> Result<Option<CornerRefusal>> {
    a.set_editing(scratch, true)?;

    // Local tolerance uses: the B-rep's own tolerance (SmTol::GetZoneTol3d)
    let brep_tol = a.brep(brep)?.tolerance();
    let zone_tol = brep_tol;
    let approx_tol = 0.001 * a.brep(brep)?.tolerance();
    let same_point_tol = 10.0 * approx_tol;
    a.set_brep_tolerance(scratch, brep_tol)?;
    // fork c8f6a31 (WR-662): the SER sites of CreateTaperExtrude.

    // Enforce head-tail order for input curves
    let mut input = fix_chain_curves_list(
        a.kernel(brep)?,
        curves.into_iter().map(Some).collect(),
        2.0 * zone_tol,
        true,
    )?
    .curves;

    if normal.length_squared() < 0.00001 {
        // compute the normal from curve sample points: ComputeCrvsNormal zeroes the caller's
        // normal before it can fail, and the fork returns its failure with that zero normal
        // (c8f6a31, `SER( SmCurve::ComputeCrvsNormal(r3DCurves, rCrvsNormal) )`)
        *normal = Vec3::ZERO;
        *normal = compute_crvs_normal(a.kernel(brep)?, &input)?;
        // snap curves to Z axis when close
        if normal.z > 0.98 {
            normal.x = 0.0;
            normal.y = 0.0;
            normal.z = 1.0;
        }
        if normal.z < -0.98 {
            normal.x = 0.0;
            normal.y = 0.0;
            normal.z = -1.0;
        }
    } else {
        // check that the curves order conforms to the specified input normal
        let computed = compute_crvs_normal(a.kernel(brep)?, &input)?;
        let angle = computed.angle_between(*normal)?;
        if (angle - PI).abs() < 0.0001 {
            // reverse all the curves, then rechain them
            for curve in &mut input {
                let interval = curve.natural_interval();
                let reversed = curve.reverse_parameterization(a.kernel(brep)?, &interval);
                reversed?;
            }
            input = fix_chain_curves_list(
                a.kernel(brep)?,
                input.into_iter().map(Some).collect(),
                2.0 * zone_tol,
                true,
            )?
            .curves;
        }
    }

    // build translation to generate the offset curves
    let mut movement = Axis2Placement::IDENTITY;
    let translation = height * *normal;
    movement.translate(translation);

    // select Left or Right hand offset
    let direction = if draft_angle_deg < 0.0 {
        OffsetDirection::RightHandSide
    } else {
        OffsetDirection::LeftHandSide
    };

    // This is the offset distance in the plane of the input curves
    let mut offset = height * det::tan(draft_angle_deg.abs() * PI / 180.0);
    if offset < 0.0 {
        offset = -offset;
    }

    // Break up all input curves at G1 discontinuities into local copies
    let mut split = Vec::new();
    for curve in &input {
        let bspline = as_bspline(a.kernel(brep)?, curve)?
            .ok_or_else(|| SolidError::invalid_input(OP, "taper curve is not a B-spline"))?;
        split.extend(bspline.subdivide_at_discontinuity(
            a.kernel(brep)?,
            ContinuityType::G1,
            ANG_TOL_DEG,
        )?);
    }

    // connect the split curves into composite curves
    let built = CompositeCurve::build_composites_from_curves(
        a.kernel(brep)?,
        split.iter().map(|c| Curve::from(c.clone())).collect(),
        same_point_tol,
        0.0,
    )?;
    // expect one composite curve
    let mut composite = built.composites.into_iter().next().ok_or_else(|| {
        SolidError::primitive(
            OP,
            PrimitiveFailure::ProfileNotOneComposite { composites: 0 },
        )
    })?;
    let mut generators = Vec::with_capacity(composite.segments().len());
    for segment in composite.segments() {
        generators.push(
            as_bspline(a.kernel(brep)?, &segment.curve)?
                .ok_or_else(|| SolidError::invalid_input(OP, "segment is not a B-spline"))?,
        );
    }
    let link = |slot: usize| {
        split
            .get(slot)
            .and_then(|curve| generators.iter().position(|g| same_curve(curve, g)))
    };
    let links = [link(0), link(1)];
    let unmarried = vec![true; split.len()];
    let mut state = TaperState {
        split,
        links,
        generators,
        unmarried,
        missing_faces: false,
    };

    // SolidCraft change (tangency-labs/smlib 54148db, e8f23e0): walls that keep their
    // curvature at the corners. Without a sharp corner the three corner rules give the
    // same walls, which the offset method builds. The tangent rule too, for lines and
    // arcs (WR-521): their walls continue exactly as their tangent planes. Other curves
    // keep the offset method.
    let mut corner = corner;
    let tangent_rule = corner == OffsetCornerType::LinearExtension;
    let has_corner = (corner == OffsetCornerType::CurveExtension || tangent_rule)
        && has_corner(a.kernel(brep)?, &composite, *normal);
    let mut exact = false;
    if has_corner && tangent_rule {
        exact = lines_and_arcs(a.kernel(brep)?, &composite, &input, brep_tol)?;
    }
    let keep_curvature = has_corner && corner == OffsetCornerType::CurveExtension;
    let tangent_planes = exact && corner == OffsetCornerType::LinearExtension;
    if corner == OffsetCornerType::CurveExtension {
        corner = OffsetCornerType::LinearExtension;
    }

    let mut empty_offsets = false;
    let mut trim_curves: Vec<Curve> = Vec::new();
    // Not upstream (#32256): the walls that keep their curvature, or continue as their tangent
    // planes, are bounded by curves two neighbours share, and the far cap by the walls' own far
    // edges. Nothing between them is further apart than the tolerance, so they are chained,
    // capped and stitched within it. At twice it, a far cap 0.00002 wide lost its sides to one
    // another.
    let exact_walls = matching == EdgeMatching::Exact && (keep_curvature || tangent_planes);

    if (keep_curvature || tangent_planes) && (!height.is_finite() || height.abs() <= brep_tol) {
        // the far end lies on the profile within the tolerance (no walls to build), or
        // nowhere
        return Err(SolidError::invalid_input(
            OP,
            "the draft height must be finite and its size over the B-rep's tolerance",
        ));
    }
    // a circle drafted inward past its centre (#22149): its cone to the apex, where nothing
    // of the profile is left to offset or to cap
    let closes = circle_closing_at_apex(
        a,
        brep,
        scratch,
        &WallsInput {
            tangent: false,
            composite: &composite,
            inputs: &input,
            normal: *normal,
            height,
            offset,
            side: direction,
            tol: brep_tol,
            exact: exact_walls,
        },
    )?;
    if closes {
        empty_offsets = true;
        a.stitch_faces(scratch, brep_tol)?;
        let faces = a.faces(scratch)?;
        a.copy_faces_into(scratch, &faces, brep)?;
    } else if keep_curvature || tangent_planes {
        let walls = curvature_keeping_walls(
            a,
            brep,
            scratch,
            &WallsInput {
                tangent: tangent_planes,
                composite: &composite,
                inputs: &input,
                normal: *normal,
                height,
                offset,
                side: direction,
                tol: brep_tol,
                exact: exact_walls,
            },
        )?;
        match walls {
            Err(refusal) => return Ok(Some(refusal)),
            Ok(far_curves) => trim_curves = far_curves,
        }
        if exact_walls {
            a.stitch_exact_faces(scratch, brep_tol)?;
            let faces = a.faces(scratch)?;
            a.copy_exact_faces_into(scratch, &faces, brep)?;
        } else {
            a.stitch_faces(scratch, brep_tol)?;
            let faces = a.faces(scratch)?;
            a.copy_faces_into(scratch, &faces, brep)?;
        }
    } else {
        // offset the composite curve - extend convex joints and intersect concave ones
        let params = OffsetParams {
            xsect_tol_3d: 2.0 * zone_tol,
            approx_tol_3d: approx_tol,
            plane_normal: *normal,
            corner,
            trim_results: true,
            offset_distance: offset,
            match_parameterization: false,
        };
        let trimmed = composite.create_trimmed_offsets(a.kernel(brep)?, direction, &params)?;

        let rule_options = |surface_intersection| OffsetRuleOptions {
            tolerance: zone_tol,
            same_point_tolerance: same_point_tol,
            offset,
            movement,
            surface_intersection,
        };

        // walls that meet across the profile before the far end (#18452): refused at the
        // lowest height where they meet
        if let Some(at) = offset_junction(a.kernel(brep)?, &trimmed, 2.0 * zone_tol)? {
            let (corner, share) = walls_meet(
                a.kernel(brep)?,
                &composite,
                direction,
                &params,
                at,
                translation,
                brep_tol,
            )?;
            return Ok(Some(CornerRefusal {
                reason: TaperCornerRefusal::WallCloses,
                corner,
                closes: WallClosing::below_far_end(share, ClosingPart::Other),
            }));
        }

        if trimmed.is_empty() {
            state.missing_faces = true;
            empty_offsets = true;
        } else {
            // reorder the trimmed offset curves back into a chain; their maps follow them
            let (curves, mut maps): (Vec<_>, Vec<_>) = trimmed
                .into_iter()
                .map(|piece| (Some(piece.curve), piece.attribute))
                .unzip();
            let chained = fix_chain_curves_list(a.kernel(brep)?, curves, 2.0 * zone_tol, true)?;
            let mut chain_maps: Vec<Option<OffsetMapAttribute>> = chained
                .origin
                .iter()
                .map(|&i| maps.get_mut(i).and_then(Option::take))
                .collect();

            // move end points to close small gaps in the head to toe curve sequence
            let fixed = crvs_fix_gaps(a.kernel(brep)?, chained.curves, 2.0 * zone_tol)?;
            let mut fixed_maps: Vec<Option<OffsetMapAttribute>> = fixed
                .chained
                .origin
                .iter()
                .map(|&i| chain_maps.get_mut(i).and_then(Option::take))
                .collect();
            trim_curves = fixed.chained.curves;
            if corner == OffsetCornerType::LinearExtension {
                merge_collinear_linear_corners(
                    a.kernel(brep)?,
                    &mut trim_curves,
                    &mut fixed_maps,
                    &fixed.chained.chain_starts,
                    &state.generators,
                    2.0 * zone_tol,
                )?;
            }

            // for every offset curve - find its original partner and build a ruled surface
            for (curve, map) in trim_curves.iter_mut().zip(fixed_maps) {
                let mut offset_curve = as_bspline(a.kernel(brep)?, curve)?
                    .ok_or_else(|| SolidError::invalid_input(OP, "offset is not a B-spline"))?;
                let result = ruled(
                    a.kernel(brep)?,
                    &mut offset_curve,
                    map,
                    &mut state,
                    rule_options(false),
                );
                *curve = Curve::from(offset_curve);
                match result {
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    // no ruled surface: skip this offset curve
                    Err(_) => {}
                    Ok(RuledWall { surface, rim, .. }) => {
                        // create a face from the ruled surface in the scratch B-rep
                        let surface = Surface::from(surface);
                        // (a B-spline surface just made: never lazy)
                        let domain = surface.natural_uv_domain_if_built();
                        if let Some(rim) = rim {
                            // SolidCraft change (#26829): the wall's edge on the profile plane
                            // is the generator itself, not its rail refined onto the offset's
                            // knots (120 rational cubic spans a quarter of a drafted ellipse)
                            let rim = Curve::from(rim);
                            a.surface_face_with_side(scratch, surface, domain, MAX_U_SIDE, rim)?;
                        } else {
                            let mut face = None;
                            let made = a.surface_face(scratch, surface, domain, &mut face);
                            made?;
                        }
                    }
                }
            }

            // unmarried curves exist when the offset curve was completely trimmed away
            if !state.missing_faces {
                state.missing_faces = state.unmarried.iter().any(|&unpaired| unpaired);
            }

            // Stitch the potential result to get the topology
            a.stitch_faces(scratch, brep_tol)?;

            // Each face should be lamina along input curve and offset curve, manifold otherwise
            for face in a.faces(scratch)? {
                if state.missing_faces {
                    break;
                }
                state.missing_faces = a.has_consecutive_lamina_edges((scratch, face))?;
            }
        }

        if state.missing_faces {
            // redo with the surface intersection method
            let surfaces = a.new_brep(brep)?;
            let intersections = a.new_brep(brep)?;
            let result = surface_intersection_method(
                a,
                brep,
                [surfaces, intersections],
                &mut composite,
                &mut state,
                direction,
                params,
                &rule_options(true),
                brep_tol,
                same_point_tol,
            );
            a.delete_brep(surfaces);
            result?;
        } else {
            let faces = a.faces(scratch)?;
            a.copy_faces_into(scratch, &faces, brep)?;
        }
    } // end the offset method

    // Optional end caps: cap construction fails for curves that are not planar and closed
    let region = (brep, a.infinite_region(brep)?);
    if end_caps == 1 || end_caps == 3 {
        crvs_cleanup(a.kernel(brep)?, &mut input, brep_tol)?;
        match cap(a, region, input, brep_tol, exact_walls) {
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            _ => {}
        }
    }
    if (end_caps == 2 || end_caps == 3) && !empty_offsets {
        // order the offsets into one or more head-tail chains (there may be two loops)
        let chained = fix_chain_curves_list(
            a.kernel(brep)?,
            trim_curves.into_iter().map(Some).collect(),
            if exact_walls {
                zone_tol
            } else {
                2.0 * zone_tol
            },
            // (the exact walls' far edges are one each: the last side of a square cap was taken
            // for the one before it, their midpoints within the tolerance)
            !exact_walls,
        )?;
        let mut rest = chained.curves;
        let mut loops = Vec::new();
        for &start in chained.chain_starts.iter().rev() {
            loops.push(rest.split_off(start.min(rest.len())));
        }
        let mut faces = Vec::new();
        for mut chain in loops.into_iter().rev() {
            // remove short curves and close resulting gaps from chain list
            crvs_cleanup(a.kernel(brep)?, &mut chain, brep_tol)?;
            faces.push(chain);
        }
        if keep_curvature || tangent_planes {
            // (not in the fork, solidcraft#38852) walls whose section split: one loop can lie in
            // another (a slot leaning out that closes at its mouth), a hole in its cap. The cap
            // of all of them together sorts them out
            let all: Vec<Curve> = faces.into_iter().flatten().collect();
            faces = if all.is_empty() { vec![] } else { vec![all] };
        }
        for chain in faces {
            match cap(a, region, chain, brep_tol, exact_walls) {
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                _ => {}
            }
        }
    }

    // clean up the Brep
    a.shrink_geometry(brep)?;
    if exact_walls && end_caps == 3 {
        a.stitch_and_orient_exact(brep)?;
    } else {
        a.stitch_and_orient(brep)?;
    }
    Ok(None)
}

/// The planar cap bounded by `curves`, in `region`; with `exact`, curves that run end to end by
/// construction (`PrimitiveAccess::exact_planar_face`).
fn cap(
    a: &mut impl PrimitiveCreationAccess,
    region: (BrepId, RegionId),
    curves: Vec<Curve>,
    tol: f64,
    exact: bool,
) -> Result<()> {
    if exact {
        return a.exact_planar_face(region, curves, tol).map(drop);
    }
    let mut face = None;
    a.planar_face(region, curves, tol, &mut face)
}

/// If `c` is a straight segment (every control point lies within `tol` of the chord between its
/// ends), returns `(start, end, unit_dir)`.
fn straight_segment(c: &BSplineCurve, tol: f64) -> Result<Option<(Point3, Point3, Vec3)>> {
    let ends = c.ends()?;
    let Some((len, dir)) = (ends.end - ends.start).length_and_unit() else {
        return Ok(None);
    };
    if len <= tol {
        return Ok(None);
    }
    let Some(nurb) = c.gw_nurb() else {
        return Ok(None);
    };
    for cp in nurb.cpts() {
        let w = if cp.w == crate::nurbs::math::NOW {
            1.0
        } else if cp.w.abs() > crate::math::EFF_ZERO {
            cp.w
        } else {
            return Ok(None);
        };
        let p = Vec3::new(cp.x / w, cp.y / w, cp.z / w);
        let d = p - ends.start;
        let along = d.dot(dir);
        if along < -tol || along > len + tol || d.cross(dir).length() > tol {
            return Ok(None);
        }
    }
    Ok(Some((ends.start, ends.end, dir)))
}

/// Under [`OffsetCornerType::LinearExtension`], each convex corner of a straight wall gets a
/// collinear extension segment ruled to a single corner vertex (a degenerate triangular face
/// coplanar with the wall, #40711). Merge any such collinear corner segment into its adjacent
/// straight wall's offset segment so the wall is built as one non-degenerate planar trapezoid.
fn merge_collinear_linear_corners(
    k: &Kernel,
    curves: &mut Vec<Curve>,
    maps: &mut Vec<Option<OffsetMapAttribute>>,
    chain_starts: &[usize],
    generators: &[BSplineCurve],
    tol: f64,
) -> Result<()> {
    if curves.len() != maps.len() || curves.len() < 2 {
        return Ok(());
    }
    let mut new_curves = Vec::with_capacity(curves.len());
    let mut new_maps = Vec::with_capacity(maps.len());
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    if chain_starts.is_empty() {
        ranges.push((0, curves.len()));
    } else {
        for (idx, &start) in chain_starts.iter().enumerate() {
            let end = chain_starts.get(idx + 1).copied().unwrap_or(curves.len());
            if start < end && end <= curves.len() {
                ranges.push((start, end));
            }
        }
    }
    for (range_start, range_end) in ranges {
        let mut chain_c: Vec<Curve> = curves.get(range_start..range_end).unwrap_or(&[]).to_vec();
        let mut chain_m: Vec<Option<OffsetMapAttribute>> =
            maps.get(range_start..range_end).unwrap_or(&[]).to_vec();
        let mut changed = true;
        while changed && chain_c.len() >= 2 {
            changed = false;
            let n = chain_c.len();
            let mut merged_pair: Option<(usize, usize, Curve, Option<OffsetMapAttribute>)> = None;
            for i in 0..n {
                let Some(map_i) = chain_m.get(i).copied().flatten() else {
                    continue;
                };
                if map_i.corner_offset {
                    continue;
                }
                let Ok(gen_idx) = usize::try_from(map_i.curve) else {
                    continue;
                };
                let Some(gen_crv) = generators.get(gen_idx) else {
                    continue;
                };
                if straight_segment(gen_crv, tol)?.is_none() {
                    continue;
                }
                let Some(bs_i) = chain_c.get(i).and_then(|c| as_bspline(k, c).ok().flatten())
                else {
                    continue;
                };
                let Some((s_i, e_i, dir_i)) = straight_segment(&bs_i, tol)? else {
                    continue;
                };
                // Check next segment (i + 1) % n and previous segment (i + n - 1) % n
                let next = (i + 1) % n;
                let prev = (i + n - 1) % n;
                for &(other, is_next) in &[(next, true), (prev, false)] {
                    let Some(map_o) = chain_m.get(other).copied().flatten() else {
                        continue;
                    };
                    if !map_o.corner_offset
                        || (map_o.curve != map_i.curve && map_o.other_curve != map_i.curve)
                    {
                        continue;
                    }
                    let Some(bs_o) = chain_c
                        .get(other)
                        .and_then(|c| as_bspline(k, c).ok().flatten())
                    else {
                        continue;
                    };
                    let Some((s_o, e_o, dir_o)) = straight_segment(&bs_o, tol)? else {
                        continue;
                    };
                    if dir_i.dot(dir_o) < 1.0 - 1.0e-10 {
                        continue;
                    }
                    let (new_start, new_end, gap) = if is_next {
                        (s_i, e_o, e_i.distance(s_o))
                    } else {
                        (s_o, e_i, e_o.distance(s_i))
                    };
                    if gap <= tol {
                        let line = BSplineCurve::create_line_segment(3, new_start, new_end)?;
                        merged_pair = Some((i, other, Curve::from(line), Some(map_i)));
                        break;
                    }
                }
                if merged_pair.is_some() {
                    break;
                }
            }
            if let Some((keep, drop_idx, line, map_i)) = merged_pair {
                if let (Some(c_slot), Some(m_slot)) = (chain_c.get_mut(keep), chain_m.get_mut(keep))
                {
                    *c_slot = line;
                    *m_slot = map_i;
                }
                chain_c.remove(drop_idx);
                chain_m.remove(drop_idx);
                changed = true;
            }
        }
        new_curves.extend(chain_c);
        new_maps.extend(chain_m);
    }
    *curves = new_curves;
    *maps = new_maps;
    Ok(())
}

/// Where three or more of the trimmed offset pieces `pieces` end at one point (within
/// `tol`, the tolerance the pieces are chained with), or `None`. The trimmed offsets of one
/// closed profile end two at each point, one piece running into the next. A third end
/// there is a wall that runs on past the point where another wall meets it: the walls meet
/// across the profile, as where a long corner extension (the tangent rule at a sharp notch)
/// reaches a wall on the far side of the profile, which the offset method's trimming
/// cannot split the section at (#18452). A piece whose ends lie within `tol` of each other
/// is left out: chaining drops it, and it ends at its neighbours' ends.
fn offset_junction(k: &Kernel, pieces: &[OffsetPiece], tol: f64) -> Result<Option<Point3>> {
    let mut ends = Vec::new();
    for piece in pieces {
        let e = piece.curve.ends(k)?;
        if e.start.distance(e.end) > tol {
            ends.push(e.start);
            ends.push(e.end);
        }
    }
    for p in &ends {
        if ends.iter().filter(|q| q.distance(*p) <= tol).count() > 2 {
            return Ok(Some(*p));
        }
    }
    Ok(None)
}

/// Halvings of the height to where walls first meet ([`walls_meet`]).
const MEETING_HALVINGS: u32 = 100;

/// The point where the walls of the draft first meet across the profile, given `at`, a
/// point where the far end's trimmed offsets meet ([`offset_junction`]): the section at a
/// fraction `f` of the height is the profile offset by `f` of the far end's offset, so the
/// lowest fraction whose section has such a junction is halved to, until the bracket is
/// within the B-rep's tolerance `tol` of the height, and the junction there is moved up by
/// that fraction of `translation`, the height; with that fraction.
fn walls_meet(
    k: &Kernel,
    composite: &CompositeCurve,
    direction: OffsetDirection,
    params: &OffsetParams,
    at: Point3,
    translation: Vec3,
    tol: f64,
) -> Result<(Point3, f64)> {
    let height = translation.length();
    let mut f_lo = 0.0;
    let mut f_hi = 1.0;
    let mut point = at;
    for _ in 0..MEETING_HALVINGS {
        if (f_hi - f_lo) * height <= tol {
            break;
        }
        let f = 0.5 * (f_lo + f_hi);
        let section = composite.create_trimmed_offsets(
            k,
            direction,
            &OffsetParams {
                offset_distance: f * params.offset_distance,
                ..*params
            },
        )?;
        match offset_junction(k, &section, params.xsect_tol_3d)? {
            Some(q) => {
                f_hi = f;
                point = q;
            }
            None => f_lo = f,
        }
    }
    Ok((point + f_hi * translation, f_hi))
}

/// The missing-face fallback: ruled surfaces of the untrimmed offsets in
/// `surfaces`, piecewise merged into `intersections`, the faces not touching their
/// generating curve's ends removed, and the rest united with the result.
fn surface_intersection_method(
    a: &mut impl PrimitiveCreationAccess,
    brep: BrepId,
    [surfaces, intersections]: [BrepId; 2],
    composite: &mut CompositeCurve,
    state: &mut TaperState,
    direction: OffsetDirection,
    params: OffsetParams,
    rule_options: &OffsetRuleOptions,
    brep_tol: f64,
    same_point_tol: f64,
) -> Result<()> {
    // Prepare breps for appropriate editing
    a.set_editing(surfaces, true)?;
    a.set_editing(intersections, true)?;
    a.set_brep_tolerance(surfaces, brep_tol)?;
    a.set_brep_tolerance(intersections, brep_tol)?;

    // offset the composite curve without trimming
    // fork c8f6a31 (WR-662): the SER sites of CreateTaperExtrude's fallback.
    sync_generators(composite, &state.generators);
    let untrimmed = composite.create_trimmed_offsets(
        a.kernel(brep)?,
        direction,
        &OffsetParams {
            trim_results: false,
            ..params
        },
    )?;
    if untrimmed.is_empty() {
        return Err(SolidError::primitive(
            OP,
            PrimitiveFailure::OffsetMakesNoCurves,
        ));
    }

    // for every offset curve - find its original partner and build a ruled surface
    for piece in untrimmed {
        let mut offset_curve = as_bspline(a.kernel(brep)?, &piece.curve)?
            .ok_or_else(|| SolidError::invalid_input(OP, "offset is not a B-spline"))?;
        match ruled(
            a.kernel(brep)?,
            &mut offset_curve,
            piece.attribute,
            state,
            *rule_options,
        ) {
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            // no ruled surface: skip this offset curve
            Err(_) => {}
            Ok(RuledWall { surface, map, .. }) => {
                let surface = Surface::from(surface);
                // (a B-spline surface just made: never lazy)
                let domain = surface.natural_uv_domain_if_built();
                let mut face = None;
                let made = a.surface_face(surfaces, surface, domain, &mut face);
                made?;
                // the ruled surface carries its offset map
                if let (Some(face), Some(map)) = (face, map) {
                    a.attach_offset_map((surfaces, face), map)?;
                }
            }
        }
    }

    // Piecewise Merge each face into the Brep
    let intersections =
        a.with_merge(brep, intersections, surfaces, brep_tol, 0.0, |a, merge| {
            a.piecewise_merge(merge, true, true)
        })?;

    // Iterate over Faces to remove extraneous faces
    for face in a.faces(intersections)? {
        // A deletion walks the shells of the whole merged B-rep, whose faces grow as the
        // square of the profile's curves, so one iteration can be long (#2756).
        a.kernel(brep)?.check_cancelled(SURFACE_INTERSECTION_OP)?;
        // the map attribute of the curve that generated the face
        let map = a
            .offset_map((intersections, face))?
            .ok_or_else(|| broken_link(FACE_NO_MAP))?;
        let index = usize::try_from(map.curve).map_err(|_| broken_link(MAP_INDEX_NEGATIVE))?;
        let corner_offset = map.corner_offset;

        // Parent curve that generated this surface
        let ends = state
            .generators
            .get(index)
            .ok_or_else(|| broken_link(MAP_PAST_GENERATORS))?
            .ends()?;

        // Compare each face vertex with the parent curve ends
        let mut connect_start = false;
        let mut connect_end = false;
        for vertex in a.face_vertices((intersections, face))? {
            if connect_start && connect_end {
                break;
            }
            let point = a.brep(intersections)?.vertex(vertex)?.point;
            if ends.start.distance(point) < same_point_tol {
                connect_start = true;
            }
            if ends.end.distance(point) < same_point_tol {
                connect_end = true;
            }
        }

        // A side generated from a corner connects to one vertex, from a curve to both
        if !(corner_offset && (connect_start || connect_end))
            && !(!corner_offset && (connect_start && connect_end))
        {
            let deleted = a.delete_face_and_free_topology((intersections, face));
            deleted?;
        }
    }

    // Boolean new extruded face to the original Brep
    a.with_merge(brep, brep, intersections, brep_tol, 0.0, |a, merge| {
        a.union(merge).map(drop)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_curves_are_found_among_the_segments_by_interval_and_ends() -> Result<()> {
        let a = BSplineCurve::create_line_segment(3, Vec3::ZERO, Vec3::X)?;
        let b = BSplineCurve::create_line_segment(3, Vec3::X, Vec3::X + Vec3::Y)?;
        let reversed = BSplineCurve::create_line_segment(3, Vec3::X, Vec3::ZERO)?;
        assert!(same_curve(&a, &a.clone()));
        assert!(!same_curve(&a, &b));
        assert!(!same_curve(&a, &reversed));

        // the composite holds the segments in its own order; the link reads the
        // segment's current state, else the split curve's
        let split = vec![a.clone(), b.clone()];
        let mut generators = vec![b.clone(), a.clone()];
        let links = [Some(1), Some(0)];
        let before = current_curve(&split, links, &generators, 0)?;
        assert_eq!(before.map(|(i, _)| (i.min(), i.max())), Some((0.0, 1.0)));
        let mut edited = BSplineCurve::create_line_segment(3, Vec3::ZERO, Vec3::X)?;
        edited.edit_parameterization(&Extent1d::from_min_max(2.0, 5.0))?;
        if let Some(target) = generators.get_mut(1) {
            *target = edited;
        }
        let after = current_curve(&split, links, &generators, 0)?;
        assert_eq!(after.map(|(i, _)| (i.min(), i.max())), Some((2.0, 5.0)));
        assert!(current_curve(&split, [None, None], &generators, 2)?.is_none());
        Ok(())
    }
}
