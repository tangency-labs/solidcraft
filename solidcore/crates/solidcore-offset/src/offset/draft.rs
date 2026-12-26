//! Not upstream (SolidCraft's draft, tangency-labs/smlib#27, #53): the surface a face of a
//! solid takes when it is drafted, turned by an angle about its line or circle on a neutral
//! plane so that it leans in going along a pull direction, kept with its definition.
//!
//! | Rust | SolidCraft |
//! |------|-----------|
//! | [`Draft`] | `smlib_draft`'s `unit` checks of the neutral normal and the pull |
//! | [`draft_surface`] | `draft_faces`: a plane tilted, a cone or cylinder about the pull drafted |
//! | [`Cone::drafted_about_plane`] | `drafted_cone` |
//! | [`DraftDefinition`] | none: the drafted surface's definition (#2485's contract) |
//! | [`DraftRefusal`] | the capi's `SMLIB_ERR_UNSUPPORTED` / `SMLIB_ERR_ARGUMENT` refusals in them |
//! | [`run_out`] | none: a picked round whose drafted cone ends in its apex part way up (#37939) |
//! | [`largest_clear_angle`], [`refuse_closing_wall`] | none: a draft into a cavity's wall refused naming the largest angle (#20767) |
//!
//! **A plane** turns about its hinge, the line where it meets the
//! neutral plane (with n the face's outward normal and N the neutral normal, the line along
//! n × N through the point of both planes), in the sense that leans it in along the pull p,
//! until it makes the draft angle θ with the pull: the draft angle is the face's angle to
//! the pull, whatever the neutral plane. With d the hinge's unit direction, chosen so that
//! sin α = (d × n) · p > 0 (α the angle between the hinge and the pull, in the face), the
//! normal goes to n cos φ + (d × n) sin φ (Rodrigues' formula) with sin φ = sin θ / sin α,
//! so that its component along the pull is sin θ; a draft steeper than the hinge allows
//! (|sin θ| > sin α) is refused. A plane that already leans against the pull, its normal
//! meeting the pull at A = n · p = sin λ (λ its own lean), turns so that the draft angle adds
//! to its lean, as a cone's turns its half-angle: the normal's component along the pull goes
//! from A to A cos φ + B sin φ = sin(λ + θ), B = sin α. With n, d × n and d orthonormal,
//! A² + B² = 1 − (d · p)², so with ψ = atan2(A, B) the turn is
//! φ = atan2(sin(λ + θ), √(cos²(λ + θ) − (d · p)²)) − ψ: no sine is inverted, so a lean
//! near square keeps its resolution. It is refused where cos(λ + θ) < |d · p| (past what the
//! hinge allows) or where |λ + θ| reaches a right angle (the face would tip past square to
//! the pull), each refusal naming the largest draft angle the face can turn by. A plane within 1e-6
//! of parallel to the pull has λ = 0 and turns as above; a plane within 1e-6 of square to
//! the pull (a top or a floor) has no side to lean and is refused. For p along N, α is
//! square and φ = θ: SolidCraft's turn about n × p. SolidCraft hinged the plane on the face's internal point moved along the
//! pull onto the neutral plane, about n × p: for a pull oblique to N that line is not on the
//! neutral plane's trace, and the plane depends on which interior point the face gives. A
//! face parallel to the neutral plane, or so near it that its hinge is not proved, is
//! refused.
//!
//! **A cone or cylinder** about the pull keeps its NURB's parameters and each control point
//! moves radially: with R0 the radius on the neutral plane and t the slope of the radius
//! along the pull, the drafted radius at height h along the pull is R0 + h tan(atan t − s θ),
//! s = 1 where the face looks away from the axis (a pin), −1 where it looks towards it (a
//! hole). Its hinge is the circle where its axis crosses the neutral plane: for a neutral
//! plane oblique to the axis that circle is not the plane's trace on the cone (an ellipse),
//! so a plane and a cone drafted about the same oblique neutral plane are hinged by
//! different rules. A rational circle scaled about its axis stays exact, and the rows of a cone's net
//! run straight along its generators, so the edit is exact (Piegl and Tiller, *The NURBS
//! Book*, 2nd ed., §8.4–8.5). The sense s is a proved sign: the surface's normal against
//! the direction away from the axis at a corner of its net, a polynomial in the stored
//! numbers enclosed in rounded interval arithmetic, refused where the enclosure holds 0.
//!
//! **What is proved.** The input thresholds are SolidCraft's acceptance tests on the input
//! (a plane within 1e-6 of parallel to the pull taken as parallel, a plane within 1e-6 of
//! square to it refused, a pull or axis at least 1e-12 out of the
//! neutral plane, an axis within 1e-9 of the pull), compared as computed. The geometric
//! decisions (the hinge's existence and conditioning, the side a plane leans to, a cone's
//! sense) are proved.
//!
//! **The contract** (#2485, #2488): a drafted surface is a plane or a cone, so it keeps its
//! analytic kind and is its definition (bound 0). The definition rides on the surface
//! ([`crate::surface::surface::Surface::procedural_blend`]): the face's surface before the
//! draft, the sense of its outer faceuse and the [`Draft`]. It is re-certified by the label
//! and the derivation: the net's analytic surface is the drafted one's kind, and its NURBS
//! form lies on both that analytic surface and the one derived from the definition
//! ([`lies_on`], to the rounding of checking it). A radial edit retains the source
//! frame on its positive neutral circle: fitted end circles supply parameter conventions,
//! while [`AnalyticSupport::build`] certifies the intended support on the edited form.

#[cfg(test)]
use crate::blend::fillet_section::interval::Ivl;
#[cfg(test)]
use crate::blend::fillet_section::station::as_b_spline;
use crate::error::{offset::OffsetFailure, Failure};
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::Point3;
use crate::math::Vec3;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::nurbs::srf_basic::{Direction, Surface as Nurb};
use crate::nurbs::srf_tool::p1::insert_knots;
use crate::offset::construction::sheets::{certified_offset, certify_regular, Regularity};
#[cfg(test)]
use crate::surface::cone::Cone;
use crate::surface::cylinder_circle::Cylinder;
#[cfg(test)]
use crate::surface::implicit::lies_on;
#[cfg(test)]
use crate::surface::implicit::Implicit;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::face::p2::outer_faceuse;
use crate::topology::{Brep, FaceId};
use crate::{Result, SolidError};

pub mod run_out;

pub(crate) use definition::net_sense;
#[cfg(test)]
use definition::proved_sign;
use definition::{cone_draft, plane_draft, wall_distance, wall_of, wall_target, Wall, OP};
pub use definition::{Draft, DraftDefinition, DraftRefusal};
pub use solidcore_kernel::offset::draft::definition;

/// The knots of `from` past those of `to`, interior values only, each as many times as
/// `from` has it more than `to` (to make `to`'s knot vector hold `from`'s).
fn missing_knots(to: &[f64], from: &[f64]) -> Vec<f64> {
    let (Some(&lo), Some(&hi)) = (from.first(), from.last()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(&x) = from.get(i) {
        let run = from.iter().skip(i).take_while(|&&y| y == x).count().max(1);
        if x > lo && x < hi {
            let have = to.iter().filter(|&&y| y == x).count();
            out.extend(std::iter::repeat_n(x, run.saturating_sub(have)));
        }
        i += run;
    }
    out
}

/// Not upstream: makes the rows of a drafted extrusion's wall (`rows[i]`, the wall's
/// columns, on knots `knots` of degree `degree`) tangent continuous, `C1`, at each joint
/// where an interior knot has multiplicity `degree` and no point moves more than `limit`.
/// Returns whether any point moved.
///
/// Each column is the certified offset of a section, and the offset of a tangent continuous
/// curve is tangent continuous. But the offset is built of Bezier pieces that meet only in
/// position, so at each joint the two pieces' end tangents differ by what each piece's fit
/// left. That angle does not shrink with the part, while a shell's wall grows with it: the
/// shell's offset of the wall refuses the joint as a crease once `sqrt 2 |d| sin(angle)` passes
/// half its tolerance (`joint_meets` in the offset's sheets).
///
/// At a joint with point `P1` between `P0` and `P2`, the one-sided derivatives are
/// `p (P1 - P0) / dL` and `p (P2 - P1) / dR`, with `dL` and `dR` the spans either side. They
/// are equal where `P1 = a P0 + b P2`, with `a = dR / (dL + dR)` and `b = dL / (dL + dR)`.
/// The three points get the least change that meets it: with `e = P1 - a P0 - b P2` and
/// `N = 1 + a^2 + b^2`, `P0 += a e / N`, `P1 -= e / N` and `P2 += b e / N`. No point moves
/// more than `|e| / N`, and a non-rational curve moves no more than its points.
///
/// Every column moves alike, so the ruled wall between them is `C1` across the joint along
/// its whole length. A closed row's seam (its first row of points its last, exactly) is a
/// joint too, its two ends moved together. Only non-rational 3D rows of degree 3 or more are
/// touched; at those degrees two joints never share a neighbour. The caller keeps the result
/// only where the wall's certificate still holds.
fn smooth_joints(rows: &mut [Vec<CPoint>], knots: &[f64], degree: usize, limit: f64) -> bool {
    if degree < 3 || rows.iter().flatten().any(|c| c.w != NOW || c.z == NOZ) {
        return false;
    }
    let (Some(&lo), Some(&hi)) = (knots.first(), knots.last()) else {
        return false;
    };
    let count = rows.len();
    // (the point before, the joint's points, the point after, dL, dR)
    let mut joints: Vec<(usize, Vec<usize>, usize, f64, f64)> = Vec::new();
    let mut runs: Vec<(usize, f64, usize)> = Vec::new();
    let mut i = 0;
    while let Some(&x) = knots.get(i) {
        let run = knots.iter().skip(i).take_while(|&&y| y == x).count().max(1);
        runs.push((i, x, run));
        i += run;
    }
    for (&(start, x, run), (&(_, before, _), &(_, after, _))) in runs
        .iter()
        .skip(1)
        .zip(runs.iter().zip(runs.iter().skip(2)))
    {
        if x > lo && x < hi && run == degree {
            // a clamped knot vector's run starting at `start` ends piece `start - 1`
            if let Some(k) = start.checked_sub(1) {
                if let Some(p0) = k.checked_sub(1) {
                    if k + 1 < count {
                        joints.push((p0, vec![k], k + 1, x - before, after - x));
                    }
                }
            }
        }
    }
    // a closed row's seam: both ends clamped, the first points the last
    let clamped = |r: Option<&(usize, f64, usize)>| r.is_some_and(|&(_, _, n)| n == degree + 1);
    if count > 3 && clamped(runs.first()) && clamped(runs.last()) && rows.first() == rows.last() {
        let next = runs.get(1).map(|&(_, x, _)| x);
        let last = runs
            .len()
            .checked_sub(2)
            .and_then(|j| runs.get(j))
            .map(|&(_, x, _)| x);
        if let (Some(next), Some(last)) = (next, last) {
            joints.push((count - 2, vec![0, count - 1], 1, hi - last, next - lo));
        }
    }
    let mut moved = false;
    for (before, at, after, dl, dr) in joints {
        moved |= smooth_joint(rows, before, &at, after, [dl, dr], limit);
    }
    moved
}

/// One joint of [`smooth_joints`]: the points of rows `before`, `at` (one point, or a seam's
/// two) and `after` in every column moved by the least change that makes the joint `C1`,
/// with spans `dl` and `dr` either side. A joint where a point would move more than `limit`
/// is left as it is. Returns whether any point moved.
fn smooth_joint(
    rows: &mut [Vec<CPoint>],
    before: usize,
    at: &[usize],
    after: usize,
    [dl, dr]: [f64; 2],
    limit: f64,
) -> bool {
    let total = dl + dr;
    if !(dl > 0.0 && dr > 0.0 && total.is_finite()) {
        return false;
    }
    let (a, b) = (dr / total, dl / total);
    let n = 1.0 + a * a + b * b;
    let Some(&first) = at.first() else {
        return false;
    };
    let columns = rows.get(first).map_or(0, Vec::len);
    let mut residuals = Vec::new();
    for c in 0..columns {
        let point = |i: usize| rows.get(i).and_then(|r| r.get(c)).copied();
        let (Some(p0), Some(p1), Some(p2)) = (point(before), point(first), point(after)) else {
            return false;
        };
        let e = [
            p1.x - a * p0.x - b * p2.x,
            p1.y - a * p0.y - b * p2.y,
            p1.z - a * p0.z - b * p2.z,
        ];
        // a joint whose points would move past `limit` is a corner of the section, not a
        // fit's leftover, and stays as it is
        let size = det::hypot(det::hypot(e[0], e[1]), e[2]) / n;
        if !matches!(
            size.partial_cmp(&limit),
            Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
        ) {
            return false;
        }
        residuals.push(e);
    }
    let mut moved = false;
    for (c, e) in residuals.into_iter().enumerate() {
        if e.iter().all(|&x| x == 0.0) {
            continue;
        }
        let shift = |p: &mut CPoint, t: f64| {
            p.x += t * e[0];
            p.y += t * e[1];
            p.z += t * e[2];
        };
        if let Some(p) = rows.get_mut(before).and_then(|r| r.get_mut(c)) {
            shift(p, a / n);
        }
        for &i in at {
            if let Some(p) = rows.get_mut(i).and_then(|r| r.get_mut(c)) {
                shift(p, -1.0 / n);
            }
        }
        if let Some(p) = rows.get_mut(after).and_then(|r| r.get_mut(c)) {
            shift(p, b / n);
        }
        moved = true;
    }
    moved
}

/// `b` in homogeneous coordinates with the weight of `a`, the two points of one row of a drafted
/// wall, so that the wall between them is ruled linearly. The two rows' offsets of a circle's arc
/// are turned on the same circles (#28777 review), so their weights agree to the rounding of the
/// knots each was refined by; what the change of weight moves the row is within the wall's
/// certificate, which reads the row as it is here. Points without weights are left as they are.
fn on_weight_of(a: CPoint, b: CPoint) -> CPoint {
    if a.w == b.w {
        return b;
    }
    let weight = |c: CPoint| if c.w == NOW { 1.0 } else { c.w };
    let scale = weight(a) / weight(b);
    CPoint::new(b.x * scale, b.y * scale, b.z * scale, a.w)
}

/// Fast eligibility and regularity phase of drafting an extruded spline wall: builds the
/// [`Wall`] via [`wall_of`] and proves both boundary rows regular via [`certify_regular`],
/// without yet fitting the certified offset nets.
fn prepare_extrusion_wall(
    k: &Kernel,
    source: &Surface,
    outward: bool,
    draft: &Draft,
) -> Result<std::result::Result<Wall, DraftRefusal>> {
    let wall = match wall_of(k, source, outward, draft, None)? {
        Ok(w) => w,
        Err(refusal) => return Ok(Err(refusal)),
    };
    for &d in &wall.d {
        match certify_regular(k, &wall.net, d, None)? {
            Regularity::Regular => {}
            Regularity::Folds { .. } => return Ok(Err(DraftRefusal::WallFolds)),
            Regularity::NotCertified => return Ok(Err(DraftRefusal::WallNotCertified)),
        }
    }
    Ok(Ok(wall))
}

/// Second phase of drafting an extruded spline wall (Not upstream, #22809): fits the ruled
/// net between the two boundary-row certified offsets ([`certified_offset`]) of `wall`,
/// merges and smooths their knots where the wall still certifies ([`smooth_joints`]), and
/// certifies the whole wall via [`wall_distance`] within [`wall_target`].
fn build_extrusion_wall(
    k: &Kernel,
    wall: &Wall,
) -> Result<std::result::Result<Surface, DraftRefusal>> {
    let target = wall_target(k);
    // each row's offset is built to a quarter of the wall's bound: the wall's certificate
    // bounds the row, swept along the pull, by its own Bernstein forms, which are looser
    // than the offset's (a factor of about 2 on the issue's outline)
    let row_target = 0.25 * target;
    let [da, db] = wall.d;
    let ga = match certified_offset(k, &wall.net, da, row_target) {
        Ok(g) => g.surface,
        Err(SolidError::NotConverged { .. }) => return Ok(Err(DraftRefusal::WallNotCertified)),
        Err(e) => return Err(e),
    };
    let gb = match certified_offset(k, &wall.net, db, row_target) {
        Ok(g) => g.surface,
        Err(SolidError::NotConverged { .. }) => return Ok(Err(DraftRefusal::WallNotCertified)),
        Err(e) => return Err(e),
    };
    // both offsets on one knot vector: each refined by the knots the other has more of
    let refined = |g: &Nurb, other: &Nurb| -> Result<Nurb> {
        let extra = missing_knots(g.u_knots(), other.u_knots());
        if extra.is_empty() {
            Ok(g.clone())
        } else {
            insert_knots(g, &extra, Direction::U)
        }
    };
    let (ga, gb) = (refined(&ga, &gb)?, refined(&gb, &ga)?);
    if ga.u_knots() != gb.u_knots() || ga.degrees().0 != gb.degrees().0 {
        return Err(SolidError::invalid_input(
            OP,
            "a drafted wall's two offsets are not on one knot vector",
        ));
    }
    let mut rows = Vec::new();
    for (ra, rb) in ga.rows().zip(gb.rows()) {
        let (Some(&a), Some(&b)) = (ra.first(), rb.last()) else {
            return Err(SolidError::invalid_input(
                OP,
                "a drafted wall's offset has no row",
            ));
        };
        rows.push(vec![a, on_weight_of(a, b)]);
    }
    // the rows made tangent continuous at their joints, each point moved no more than
    // a row's own bound, and kept where the wall still certifies; otherwise the rows as built
    let mut smooth = rows.clone();
    let mut candidates = Vec::new();
    if smooth_joints(&mut smooth, ga.u_knots(), ga.degrees().0, row_target) {
        candidates.push(smooth);
    }
    candidates.push(rows);
    let mut certified = None;
    for points in candidates {
        let net = Nurb::new(
            points,
            ga.degrees().0,
            1,
            ga.u_knots().to_vec(),
            wall.net.v_knots().to_vec(),
        )?;
        let bound = wall_distance(k, wall, &net)?;
        if matches!(
            bound.partial_cmp(&target),
            Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
        ) {
            certified = Some(net);
            break;
        }
    }
    let Some(mut net) = certified else {
        return Ok(Err(DraftRefusal::WallNotCertified));
    };
    if wall.swapped {
        net.swap_uv();
    }
    Ok(Ok(Surface::from(BSplineSurface::from_nurb(net, false))))
}

/// Not upstream (#22809): the drafted surface of a face on `source`, a surface swept
/// straight along the pull (the side of an extruded outline), about a neutral plane across
/// the pull. Each point C(u) of the section on the neutral plane moves along the section's
/// outward normal n(u) by `-h tan(angle)` at height h along the pull, so every ruling turns
/// by the draft angle about the section's tangent: S(u, h) = C(u) + h (p - tan(angle) n(u)).
/// The offset of a spline section is no spline, so the net is certified, not exact: the
/// ruled net between the wall's two rows, each the boundary row of the certified offset
/// ([`certified_offset`]) of the source continued to the wall by that row's distance, their
/// knots merged and made tangent continuous at the offsets' joints where the wall still
/// certifies ([`smooth_joints`]), then certified as a whole ([`wall_distance`]) within
/// [`wall_target`]. A circle's arc has turned, rational offsets, and so a rational wall. The net
/// keeps the source's parameters (its straight direction stretched
/// past the face by [`WALL_MARGIN`]), so the face's trims stay on it. Both rows' offsets
/// must be proved regular ([`certify_regular`]): the offset distance is linear in the height
/// and each point's regularity `1 - d k` linear in the distance, so the two rows prove the
/// wall.
///
/// # Errors
///
/// Those of [`wall_of`], the offsets and the certificate. A source not swept along the pull,
/// a wall that folds or one not certified is an `Ok(Err(refusal))`.
#[cfg(test)]
fn drafted_extrusion(
    k: &Kernel,
    source: &Surface,
    outward: bool,
    draft: &Draft,
) -> Result<std::result::Result<Surface, DraftRefusal>> {
    let wall = match prepare_extrusion_wall(k, source, outward, draft)? {
        Ok(w) => w,
        Err(refusal) => return Ok(Err(refusal)),
    };
    build_extrusion_wall(k, &wall)
}
/// The refusal of face `f` of the caller's body, which has no surface or no face use
/// (`missing_surface`), with the capi's status for it, `SM_ERR_INVALID_INPUT`.
fn invalid(f: FaceId, missing_surface: bool) -> SolidError {
    let failure = if missing_surface {
        OffsetFailure::FaceHasNoSurface { face: f }
    } else {
        OffsetFailure::FaceHasNoOuterFaceuse { face: f }
    };
    Failure::new(OP, failure)
        .with_status(crate::error::SM_ERR_INVALID_INPUT)
        .into_error()
}

enum PendingDraftFace {
    Ready(Box<Surface>),
    Wall {
        face: FaceId,
        outward: bool,
        wall: Wall,
    },
}

fn finalize_draft_face(
    k: &Kernel,
    surf: &Surface,
    outward: bool,
    draft: &Draft,
    mut drafted: Surface,
) -> Result<Surface> {
    let definition = DraftDefinition::create(k, surf, outward, *draft)?;
    definition.recertify(k, &drafted)?;
    drafted.set_draft_definition(definition);
    Ok(drafted)
}

fn prepare_draft_face(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    draft: &Draft,
) -> Result<std::result::Result<PendingDraftFace, DraftRefusal>> {
    let fu = outer_faceuse(b, f)?;
    let surf = b.face(f)?.surface.as_ref();
    let (Some(surf), Some(fu)) = (surf, fu) else {
        return Err(invalid(f, surf.is_none()));
    };
    let outward = b.faceuse(fu)?.orientation == OrientType::Same;
    let ready = match surf.kind_with_nurb(k)? {
        SurfaceKind::Cone(c) => {
            let axial_span = crate::topology::face::p1::certified_uv_trim_domain(k, b, f)?
                .and_then(|dom| {
                    let (lo, hi) = if c.rev.swap_uv() {
                        (dom.u_min(), dom.u_max())
                    } else {
                        (dom.v_min(), dom.v_max())
                    };
                    (lo.is_finite() && hi.is_finite() && lo < hi).then_some([lo, hi])
                });
            match c.drafted_about_plane_in_span(k, outward, draft, axial_span)? {
                Ok(cone) => Surface::from(cone),
                Err(refusal) => return Ok(Err(refusal)),
            }
        }
        SurfaceKind::Plane(plane) => {
            let mut n = plane.position().z_axis();
            if !outward {
                n = -n;
            }
            let d = match plane_draft(plane.position().origin(), n, draft) {
                Ok(d) => d,
                Err(refusal) => return Ok(Err(refusal)),
            };
            let mut tilted = surf.copy(k)?;
            tilted.clear_definition();
            let face_dom = b.face(f)?.uv_domain;
            let nat = tilted.natural_uv_domain_with_nurb(k)?;
            let valid = |d: crate::geom::extent2d::Extent2d| {
                d.u_min().is_finite()
                    && d.u_max().is_finite()
                    && d.v_min().is_finite()
                    && d.v_max().is_finite()
                    && d.u_min() <= d.u_max()
                    && d.v_min() <= d.v_max()
            };
            if valid(face_dom) && valid(nat) {
                let expanded = crate::geom::extent2d::Extent2d::from_bounds(
                    nat.u_min().min(face_dom.u_min()),
                    nat.v_min().min(face_dom.v_min()),
                    nat.u_max().max(face_dom.u_max()),
                    nat.v_max().max(face_dom.v_max()),
                );
                if expanded != nat {
                    tilted.adjust_step_uv_domain(k, &expanded)?;
                }
            }
            let mut turn = Axis2Placement::IDENTITY;
            turn.rotate_about_axis_at_point(d.turn, d.hinge, d.axis);
            tilted.transform(k, &turn, None)?;
            tilted
        }
        _ => {
            let wall = match prepare_extrusion_wall(k, surf, outward, draft)? {
                Ok(w) => w,
                Err(refusal) => return Ok(Err(refusal)),
            };
            return Ok(Ok(PendingDraftFace::Wall {
                face: f,
                outward,
                wall,
            }));
        }
    };
    let finalized = finalize_draft_face(k, surf, outward, draft, ready)?;
    Ok(Ok(PendingDraftFace::Ready(Box::new(finalized))))
}

fn finish_pending_draft_face(
    k: &Kernel,
    b: &Brep,
    draft: &Draft,
    item: PendingDraftFace,
) -> Result<std::result::Result<Surface, DraftRefusal>> {
    match item {
        PendingDraftFace::Ready(surface) => Ok(Ok(*surface)),
        PendingDraftFace::Wall {
            face,
            outward,
            wall,
        } => {
            let Some(surf) = b.face(face)?.surface.as_ref() else {
                return Err(invalid(face, true));
            };
            let drafted = match build_extrusion_wall(k, &wall)? {
                Ok(wall_surface) => wall_surface,
                Err(refusal) => return Ok(Err(refusal)),
            };
            Ok(Ok(finalize_draft_face(k, surf, outward, draft, drafted)?))
        }
    }
}

/// The surface face `f` of a solid takes drafted by `draft`, with its definition
/// ([`DraftDefinition`], re-certified before it is returned): a plane not square to the
/// pull turned about its hinge on the neutral plane, a cone or cylinder about the pull the cone
/// [`Cone::drafted_about_plane`] gives. The face's outward sense is read off its outer
/// faceuse ([`outer_faceuse`]).
///
/// # Errors
///
/// `SM_ERR_INVALID_INPUT` for a face without a surface or without an outer faceuse; those
/// of the surface's kind, copy, transform and evaluations, and of the re-certification. A
/// face that cannot be drafted is an `Ok(Err(refusal))`.
pub fn draft_surface(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    draft: &Draft,
) -> Result<std::result::Result<Surface, DraftRefusal>> {
    let pending = match prepare_draft_face(k, b, f, draft)? {
        Ok(item) => item,
        Err(refusal) => return Ok(Err(refusal)),
    };
    finish_pending_draft_face(k, b, draft, pending)
}

/// Drafted surfaces for all picked `faces` of `b` under `draft`, running fast per-face
/// eligibility and regularity checks plus [`refuse_closing_wall`] before building expensive
/// certified B-spline offset walls.
///
/// # Errors
///
/// As [`draft_surface`] and [`refuse_closing_wall`].
pub fn draft_surfaces(
    k: &Kernel,
    b: &Brep,
    faces: &[FaceId],
    draft: &Draft,
) -> Result<std::result::Result<Vec<Surface>, DraftRefusal>> {
    let mut pending = Vec::new();
    for &f in faces {
        k.check_cancelled(OP)?;
        let item = match prepare_draft_face(k, b, f, draft)? {
            Ok(item) => item,
            Err(refusal) => return Ok(Err(refusal)),
        };
        pending.push(item);
    }

    // Check closing walls before spending time fitting certified B-spline offset nets.
    refuse_closing_wall(k, b, faces, draft)?;

    let mut surfaces = Vec::new();
    for item in pending {
        k.check_cancelled(OP)?;
        match finish_pending_draft_face(k, b, draft, item)? {
            Ok(surface) => surfaces.push(surface),
            Err(refusal) => return Ok(Err(refusal)),
        }
    }
    Ok(Ok(surfaces))
}

/// Not upstream (#20767): the largest draft angle at which face `f` of `b`, a cone or
/// cylinder about the pull, stays clear of another shell of the body (a cavity's wall, or
/// another lump), with the face of that shell it meets first; `None` where no shell is
/// reached by a draft the way `draft` leans, or none is of the kind the bound is exact for.
///
/// Drafted by θ, the face's cone is the radius r0 + h tan(atan t − s θ) at height h along
/// the pull above its hinge circle (radius r0, slope t, sense s: the module's header). It
/// passes through a point at height h and distance ρ from the axis where s θ is
/// ψ = atan t − atan σ, σ = (ρ − r0) / h: as θ grows from 0 the cone sweeps, at each height,
/// the points whose ψ lies between 0 and s θ, so it reaches a shell first at the least |ψ|
/// of the shell's points on that side. For a shell all of whose faces are cones or cylinders
/// about the same axis or planes across it, lying wholly on one side of the neutral plane
/// and within the face's span of heights, that least |ψ| is at a vertex: on a plane across
/// the axis σ is monotone in ρ; along a generator of a cone σ is a ratio of linear functions of
/// h without a pole, so monotone; on a circle about the axis it is constant; and every
/// edge of such a shell is a circle about the axis or a generator, each with its vertices.
/// A shell of another kind is not bounded here (the local operation's check still
/// judges the body built).
///
/// "About the same axis" is held to the body's tolerance over the shell's own extent, not to
/// a direction's rounding: a cone's axis may leave the drafted axis by no more than the
/// tolerance beside each of its vertices (the departure is linear along it, so largest at
/// the ends of its span), and the tilt of a cone's axis or a plane's normal, times the
/// farthest of its points from the axis, may move them along the pull by no more than the
/// tolerance. A shell coaxial only to a direction's rounding (a radius-9 circle 900 up an
/// axis 4e-5 off sits 0.036 off the axis) gets no bound: on a circle off the axis ψ is not
/// constant, and its least could lie between the circle's vertices.
///
/// A shell holding a face of `drafted` (the faces the same call drafts) gets no bound: its
/// faces move too, so its undrafted vertices say nothing of where the drafted walls meet.
/// Such a draft is left to the local operation's check.
///
/// The angle is computed as the doubles give it, not enclosed: a draft within rounding of
/// it may be decided either way, as at that angle the wall is a line wide. A shell off the
/// axis by up to the tolerance moves the angle by about tolerance / h.
///
/// # Errors
///
/// `SM_ERR_INVALID_INPUT` for a face without a surface or an outer faceuse; those of the
/// surfaces' kinds and of the topology queries.
pub fn largest_clear_angle(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    drafted: &[FaceId],
    draft: &Draft,
) -> Result<Option<(f64, FaceId)>> {
    use crate::topology::face::p4::vertices;
    use std::collections::{BTreeMap, BTreeSet};
    let fu = outer_faceuse(b, f)?;
    let surf = b.face(f)?.surface.as_ref();
    let (Some(surf), Some(fu)) = (surf, fu) else {
        return Err(invalid(f, surf.is_none()));
    };
    let outward = b.faceuse(fu)?.orientation == OrientType::Same;
    let d = match surf.kind_with_nurb(k)? {
        SurfaceKind::Cone(cone) => match cone_draft(cone, outward, draft)? {
            Ok(d) => d,
            Err(_) => return Ok(None),
        },
        _ => return Ok(None),
    };
    let lean = d.lean * draft.angle;
    let height = |p: Point3| (p - d.centre).dot(d.along);
    let off_axis = |p: Point3| {
        let r = p - d.centre;
        (r - d.along * r.dot(d.along)).length()
    };
    // the sine of the angle between a direction and the axis, `None` for no direction
    let tilt = |v: Vec3| {
        let len = v.length();
        (len > 0.0 && len.is_finite()).then(|| (v.cross(d.along).length() / len).min(1.0))
    };
    // the face's span of heights, from its vertices (its edges are circles about the axis or
    // generators)
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for v in vertices(b, f, None, false, None)? {
        let h = height(b.vertex(v)?.point);
        lo = lo.min(h);
        hi = hi.max(h);
    }
    // the shells a face's two faceuses lie in
    let shells_of = |g: FaceId| -> Result<BTreeSet<crate::topology::ShellId>> {
        let mut out = BTreeSet::new();
        if let Some(use_) = b.face(g)?.faceuse {
            let use_ = b.faceuse(use_)?;
            out.extend(use_.shell);
            if let Some(mate) = use_.mate {
                out.extend(b.faceuse(mate)?.shell);
            }
        }
        Ok(out)
    };
    let own = shells_of(f)?;
    let mut others: BTreeMap<crate::topology::ShellId, Vec<FaceId>> = BTreeMap::new();
    for g in crate::topology::brep::p1::faces(b, None)? {
        for s in shells_of(g)? {
            if !own.contains(&s) {
                others.entry(s).or_default().push(g);
            }
        }
    }
    let tolerance = b.tolerance();
    let mut least: Option<(f64, FaceId)> = None;
    'shells: for faces in others.values() {
        if faces.iter().any(|g| drafted.contains(g)) {
            continue;
        }
        let mut shell_least: Option<(f64, FaceId)> = None;
        let mut side = 0.0;
        for &g in faces {
            let Some(surface) = b.face(g)?.surface.as_ref() else {
                continue 'shells;
            };
            let mut points = Vec::new();
            for v in vertices(b, g, None, false, None)? {
                points.push(b.vertex(v)?.point);
            }
            let reach = points.iter().fold(0.0_f64, |m, &p| m.max(off_axis(p)));
            let about_axis = match surface.kind_with_nurb(k)? {
                // a plane across the axis: its tilt moves no point of it (within `reach` of
                // the axis, its origin's distance more) along the pull past the tolerance
                SurfaceKind::Plane(plane) => {
                    let frame = plane.position();
                    tilt(frame.z_axis())
                        .is_some_and(|t| t * (reach + off_axis(frame.origin())) <= tolerance)
                }
                // a cone about the axis: its axis beside each vertex within the tolerance of
                // the drafted axis, and its tilt moving no point along the pull past it
                SurfaceKind::Cone(cone) => {
                    let frame = cone.canonical().origin;
                    let z = frame.x_axis().cross(frame.y_axis());
                    let o = frame.origin();
                    tilt(z).is_some_and(|t| {
                        let z = z * (1.0 / z.length());
                        t * reach <= tolerance
                            && points
                                .iter()
                                .all(|&p| off_axis(o + z * (p - o).dot(z)) <= tolerance)
                    })
                }
                _ => false,
            };
            if !about_axis {
                continue 'shells;
            }
            for p in points {
                let h = height(p);
                // on one side of the neutral plane, off it by more than the tolerance, inside
                // the face's span
                if !(h > lo && h < hi && h.abs() > tolerance) || h.signum() * side < 0.0 {
                    continue 'shells;
                }
                side = h.signum();
                let psi = det::atan(d.slope) - det::atan((off_axis(p) - d.r0) / h);
                if psi * lean > 0.0 && shell_least.is_none_or(|(at, _)| psi.abs() < at) {
                    shell_least = Some((psi.abs(), g));
                }
            }
        }
        if let Some((at, g)) = shell_least {
            if least.is_none_or(|(was, _)| at < was) {
                least = Some((at, g));
            }
        }
    }
    Ok(least)
}

/// Not upstream (#20767): refuses the draft of `faces` of `b` by `draft` where the drafted
/// cone of one of them would reach another shell of the body, closing the wall between them
/// ([`largest_clear_angle`], each face against the shells none of `faces` lies on):
/// [`OffsetFailure::DraftClosesWall`] with the largest angle that keeps the wall, for the
/// first of `faces` that reaches one. A face of another kind, or a shell the bound does not
/// cover, passes.
///
/// # Errors
///
/// [`OffsetFailure::DraftClosesWall`]; those of [`largest_clear_angle`].
pub fn refuse_closing_wall(k: &Kernel, b: &Brep, faces: &[FaceId], draft: &Draft) -> Result<()> {
    for &f in faces {
        if let Some((largest, wall)) = largest_clear_angle(k, b, f, faces, draft)? {
            if draft.angle.abs() >= largest {
                return Err(Failure::new(
                    OP,
                    OffsetFailure::DraftClosesWall {
                        face: f,
                        wall,
                        largest,
                    },
                )
                .into_error());
            }
        }
    }
    Ok(())
}

/// Points tried on each edge of a face by [`drafted_through`], its ends included.
const THROUGH_POINTS: usize = 17;

/// A face a draft would have to cut through ([`drafted_through`]): the drafted face, the face
/// it runs into, a point of that face inside the band the draft takes off or adds, and how far
/// that point lies past the drafted plane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DraftedThrough {
    /// The drafted face.
    pub drafted: FaceId,
    /// The face it runs into.
    pub through: FaceId,
    /// A point of `through` in the band between the face's plane and its drafted plane.
    pub at: Point3,
    /// The point's distance past the drafted plane: the face reaches at least this far in.
    pub depth: f64,
}

/// Not upstream: a face of `b` that drafting the plane faces `faces` onto the planes `surfaces`
/// (in the same order) would cut through. A draft replaces each face by its drafted plane and
/// extends or trims the faces around it ([`crate::topology::brep::local_operation`]); a face that
/// meets no drafted face, not even at a vertex, but has a point between a drafted face's plane
/// and its drafted plane, over the face itself, would be cut through, a change of topology the
/// draft does not make (a hole whose wall passes within the draft of the side, #19686).
///
/// The point is proved, not estimated: it is one of the face's vertices or a point evaluated on
/// one of its edges' curves, and it lies past each plane by more than the edge's or vertex's
/// tolerance and the rounding of the comparison. It lies over the drafted face when its foot on
/// the face's plane is classified inside the face's trimmed area, off its edges and vertices, by
/// the face's own point classification against its loops
/// ([`crate::query::face::p1::point_3d_classify_at`]), so a point beside a face that is not a
/// rectangle (an L, a face with a hole) is not taken for one over it. The classification runs on
/// `b` in place, its lazy caches as upstream's const query keeps them. A face with no such point
/// among those tried is not reported; a pair that is not two planes is skipped.
///
/// # Errors
///
/// Those of reading the faces, edges, vertices and surfaces, of evaluating the curves and of
/// the point classification.
pub fn drafted_through(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    surfaces: &[Surface],
) -> Result<Option<DraftedThrough>> {
    // each drafted plane face: its plane's origin and outward normal, and its drafted plane's
    let mut bands = Vec::new();
    for (&f, drafted) in faces.iter().zip(surfaces) {
        let (Some(surf), Some(fu)) = (b.face(f)?.surface.as_ref(), outer_faceuse(b, f)?) else {
            continue;
        };
        let (SurfaceKind::Plane(plane), SurfaceKind::Plane(tilted)) =
            (surf.kind_with_nurb(k)?, drafted.kind_with_nurb(k)?)
        else {
            continue;
        };
        let sense = if b.faceuse(fu)?.orientation == OrientType::Same {
            1.0
        } else {
            -1.0
        };
        let (at, tilted_at) = (plane.position(), tilted.position());
        bands.push((
            f,
            at.origin(),
            at.z_axis() * sense,
            tilted_at.origin(),
            tilted_at.z_axis() * sense,
        ));
    }
    drafted_through_bands(k, b, faces, &bands)
}

/// [`drafted_through`] directly from `draft` for the planar faces among `faces`, without
/// requiring drafted surfaces to have been built for non-planar faces (used on early refusal
/// paths so `DraftCutsThrough` diagnostics remain available).
///
/// # Errors
///
/// As [`drafted_through`].
pub fn drafted_through_draft(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    draft: &Draft,
) -> Result<Option<DraftedThrough>> {
    let mut bands = Vec::new();
    for &f in faces {
        let (Some(surf), Some(fu)) = (b.face(f)?.surface.as_ref(), outer_faceuse(b, f)?) else {
            continue;
        };
        let SurfaceKind::Plane(plane) = surf.kind_with_nurb(k)? else {
            continue;
        };
        let outward = b.faceuse(fu)?.orientation == OrientType::Same;
        let sense = if outward { 1.0 } else { -1.0 };
        let at = plane.position();
        let n = at.z_axis() * sense;
        let Ok(d) = plane_draft(at.origin(), n, draft) else {
            continue;
        };
        let mut tilted = surf.copy(k)?;
        tilted.clear_definition();
        let mut turn = Axis2Placement::IDENTITY;
        turn.rotate_about_axis_at_point(d.turn, d.hinge, d.axis);
        tilted.transform(k, &turn, None)?;
        let SurfaceKind::Plane(tilted_plane) = tilted.kind_with_nurb(k)? else {
            continue;
        };
        let tilted_at = tilted_plane.position();
        bands.push((
            f,
            at.origin(),
            n,
            tilted_at.origin(),
            tilted_at.z_axis() * sense,
        ));
    }
    drafted_through_bands(k, b, faces, &bands)
}

fn drafted_through_bands(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    bands: &[(FaceId, Point3, Vec3, Point3, Vec3)],
) -> Result<Option<DraftedThrough>> {
    use crate::intersect::point_class::{PointClassType, PointClassification};
    use crate::query::face::p1::{point_3d_classify_at, Point3dClassifyOptions};
    use crate::topology::face::p4::{edges, vertices};
    if bands.is_empty() {
        return Ok(None);
    }
    // what touches a drafted face: its edges' and vertices' other faces are trimmed or extended
    let face_set: std::collections::BTreeSet<FaceId> = faces.iter().copied().collect();
    let mut near_edges = std::collections::BTreeSet::new();
    let mut near_vertices = std::collections::BTreeSet::new();
    for &f in faces {
        near_edges.extend(edges(b, f, None, false, None)?);
        near_vertices.extend(vertices(b, f, None, false, None)?);
    }
    for g in crate::topology::brep::p1::faces(b, None)? {
        if face_set.contains(&g) {
            continue;
        }
        let g_edges = edges(b, g, None, false, None)?;
        let g_vertices = vertices(b, g, None, false, None)?;
        if g_edges.iter().any(|e| near_edges.contains(e))
            || g_vertices.iter().any(|v| near_vertices.contains(v))
        {
            continue;
        }
        let mut points = Vec::new();
        for &vx in &g_vertices {
            let vertex = b.vertex(vx)?;
            points.push((vertex.point, vertex.tolerance));
        }
        for &e in &g_edges {
            let edge = b.edge(e)?;
            let Some(curve) = edge.curve.as_ref() else {
                continue;
            };
            let (t0, t1) = (edge.interval.min(), edge.interval.max());
            if !(t0.is_finite() && t1.is_finite() && t0 <= t1) {
                continue;
            }
            for i in 0..THROUGH_POINTS {
                let s = i as f64 / (THROUGH_POINTS - 1) as f64;
                points.push((curve.evaluate_point(k, t0 + (t1 - t0) * s)?, edge.tolerance));
            }
        }
        let mut deepest: Option<DraftedThrough> = None;
        for &(f, origin, n, hinge, normal) in bands {
            for &(q, tol) in &points {
                let (to_face, to_drafted) = (q - origin, q - hinge);
                // the comparisons' rounding: a few units in the last place of the largest term
                let scale = [
                    q.x, q.y, q.z, origin.x, origin.y, origin.z, hinge.x, hinge.y, hinge.z,
                ]
                .iter()
                .fold(1.0_f64, |m, c| m.max(c.abs()));
                let margin = tol.max(0.0) + 64.0 * f64::EPSILON * scale;
                let (a, d) = (n.dot(to_face), normal.dot(to_drafted));
                let between = (a < -margin && d > margin) || (a > margin && d < -margin);
                if !between || deepest.is_some_and(|w| d.abs() <= w.depth) {
                    continue;
                }
                // its foot on the face's plane, inside the face's trimmed area
                let mut pc = PointClassification::new(margin);
                point_3d_classify_at(
                    k,
                    b,
                    f,
                    q - n * a,
                    margin,
                    true,
                    &mut pc,
                    Point3dClassifyOptions::default(),
                )?;
                if pc.point_class() == PointClassType::Face {
                    deepest = Some(DraftedThrough {
                        drafted: f,
                        through: g,
                        at: q,
                        depth: d.abs(),
                    });
                }
            }
        }
        if deepest.is_some() {
            return Ok(deepest);
        }
    }
    Ok(None)
}

/// A face of a round in [`full_round_followers`]: the face, its surface and its tolerance.
type Piece<'a> = (FaceId, &'a Surface, f64);

/// Each face of a round that follows and the surface it takes ([`full_round_followers`]).
type Grown = Vec<(FaceId, Surface)>;

/// The full-round ends that follow drafted walls: each round of `b` beside a face in `picked`,
/// not itself picked, on a cylinder tangent along shared edges to exactly two picked planes on
/// opposite sides of it, with the surface each of its faces takes. A round is grown across its
/// edges from a face beside a picked wall to the faces on the same cylinder (a cylinder's seam
/// can split a round in two faces, each touching one wall), as [`Cylinder::same_cylinder`]
/// reads it within the larger of the two faces' tolerances. Every test that a line or plane
/// runs along the round's axis counts the tilt over the round's length along that axis (from
/// its vertices) against a tolerance of the body: the axis across the pull within the round's
/// face tolerance, each wall's plane and its drafted plane along the axis within the tolerance
/// of the edges the wall shares with the round. A wall is tangent to the round where its
/// distance from the axis is the radius within that edge tolerance.
///
/// The new cylinder keeps the old one's axis direction and is tangent to both walls' drafted
/// planes (`drafted[i]` is `picked[i]`'s), and its tip (its farthest point along the pull, on
/// the side away from the walls) keeps its height: with the axis origin moved by x along the
/// tip direction e1 and y across it (e2 = axis × e1), and the radius r', each wall's plane
/// (o, n, n facing away from the axis) gives x (e1·n) + y (e2·n) + r' = (o − a)·n, and the tip
/// x + r' = r: the circle tangent to three lines in the section across the axis, three linear
/// equations. The side the walls lie on is read from their vertices (the one farthest along the
/// pull from the axis), and both walls must lie on the same side. Each face of the round takes
/// that cylinder made from its own surface: offset along its net's normal by the change of
/// radius times the net's proved sense ([`net_sense`]), then moved, so its UV trims keep their
/// parameters. A round whose walls are not two such planes, whose drafted walls leave its axis,
/// whose equations have no positive finite radius (the walls meet before the tip, or a
/// singular system), or with a hole through its tip wider than the new round ([`holes_fit`])
/// is not a follower and stays as the draft finds it.
///
/// # Errors
///
/// Those of the topology reads, the tolerances and the offset surface; a cancelled run.
pub fn full_round_followers(
    k: &Kernel,
    b: &Brep,
    picked: &[FaceId],
    drafted: &[Surface],
    draft: &Draft,
) -> Result<Vec<(FaceId, Surface)>> {
    Ok(full_rounds(k, b, picked, drafted, draft)?.0)
}

/// [`full_round_followers`], with each follower's new round as the draft is to build it
/// ([`FollowedRound`]): what [`walls_end_on_their_rounds`] judges the drafted body by.
///
/// # Errors
///
/// Those of [`full_round_followers`].
pub fn full_round_followers_and_lines(
    k: &Kernel,
    b: &Brep,
    picked: &[FaceId],
    drafted: &[Surface],
    draft: &Draft,
) -> Result<(Grown, Vec<FollowedRound>)> {
    let (followers, _, lines) = full_rounds(k, b, picked, drafted, draft)?;
    Ok((followers, lines))
}

/// What a draft does with the full rounds beside its picked faces, read before drafting: the
/// faces of the rounds that follow the drafted walls ([`full_round_followers`]), and those of
/// the rounds a hole through their tip keeps as they are ([`holes_fit`]). Any other full round
/// is left as the draft finds it. A caller decides by it before drafting (Parting Draft lets only
/// the following rounds through, and lists the held ones).
#[derive(Debug, Clone, Default)]
pub struct FullRoundOutcomes {
    /// The faces of the rounds the draft gives a new cylinder tangent to both drafted walls.
    pub following: Vec<FaceId>,
    /// The faces of the rounds a hole through their tip keeps as they are.
    pub held: Vec<FaceId>,
}

/// The [`FullRoundOutcomes`] of drafting `picked` to `drafted`: the same search as
/// [`full_round_followers`], nothing drafted.
///
/// # Errors
///
/// Those of [`full_round_followers`].
pub fn full_round_outcomes(
    k: &Kernel,
    b: &Brep,
    picked: &[FaceId],
    drafted: &[Surface],
    draft: &Draft,
) -> Result<FullRoundOutcomes> {
    let (following, held, _) = full_rounds(k, b, picked, drafted, draft)?;
    Ok(FullRoundOutcomes {
        following: following.into_iter().map(|(f, _)| f).collect(),
        held,
    })
}

/// [`full_round_followers`]'s followers, the faces of the rounds a hole through their tip
/// holds ([`full_round_outcomes`]), and each follower's new round
/// ([`full_round_followers_and_lines`]).
fn full_rounds(
    k: &Kernel,
    b: &Brep,
    picked: &[FaceId],
    drafted: &[Surface],
    draft: &Draft,
) -> Result<(Grown, Vec<FaceId>, Vec<FollowedRound>)> {
    use crate::surface::implicit::AnalyticSupport;
    use crate::topology::face::p2::tolerance as face_tolerance;
    use crate::topology::topology_traverser::face_edges;
    let Some((_, pull)) = draft.pull().length_and_unit() else {
        return Ok((Vec::new(), Vec::new(), Vec::new()));
    };
    // the face across edge `e` from face `f`, on a manifold edge
    let across = |e, f| -> Result<Option<FaceId>> {
        Ok(match crate::topology::edge::faces(b, e, None)?.as_slice() {
            [a, c] if *a == f => Some(*c),
            [a, c] if *c == f => Some(*a),
            _ => None,
        })
    };
    // a face on a cylinder: its surface, the cylinder and the face's tolerance
    let cylinder_of = |f: FaceId| -> Result<Option<(&Surface, Cylinder, f64)>> {
        let Some(own) = b.face(f)?.surface.as_ref() else {
            return Ok(None);
        };
        let Some(AnalyticSupport::Cylinder { placement, radius }) = AnalyticSupport::of(own) else {
            return Ok(None);
        };
        let Some((_, axis)) = placement
            .x_axis()
            .cross(placement.y_axis())
            .length_and_unit()
        else {
            return Ok(None);
        };
        let cylinder = Cylinder {
            origin: placement.origin(),
            axis,
            radius,
        };
        Ok(Some((own, cylinder, face_tolerance(b, f)?)))
    };
    let mut out = Vec::new();
    let mut held = Vec::new();
    let mut lines = Vec::new();
    let mut seen: Vec<FaceId> = Vec::new();
    for &p in picked {
        for e in face_edges(b, p)? {
            k.check_cancelled(OP)?;
            let Some(start) = across(e, p)? else {
                continue;
            };
            if picked.contains(&start) || seen.contains(&start) {
                continue;
            }
            let Some((own, cylinder, tol)) = cylinder_of(start)? else {
                continue;
            };
            seen.push(start);
            let mut round: Vec<Piece<'_>> = vec![(start, own, tol)];
            let mut next = 0;
            while let Some(&(f, ..)) = round.get(next) {
                next += 1;
                for e in face_edges(b, f)? {
                    let Some(g) = across(e, f)? else {
                        continue;
                    };
                    if picked.contains(&g) || seen.contains(&g) {
                        continue;
                    }
                    if let Some((other_own, other, other_tol)) = cylinder_of(g)? {
                        if cylinder.same_cylinder(&other, tol.max(other_tol)) {
                            seen.push(g);
                            round.push((g, other_own, other_tol));
                        }
                    }
                }
            }
            if let Some((grown, line)) =
                follow_round(k, b, picked, drafted, pull, &cylinder, &round, &mut held)?
            {
                out.extend(grown);
                lines.push(line);
            }
        }
    }
    Ok((out, held, lines))
}

/// A full round that follows its drafted walls ([`full_round_followers_and_lines`]), as the
/// draft is to build it: its new cylinder (axis through `origin` along the unit `axis`, of
/// `radius`), for each of its two walls the unit direction `m` from the axis to the line where
/// the wall's drafted plane touches the cylinder and the unit direction `w` along that plane
/// away from the round's tip, square to the axis, and the round's extent along the axis from
/// `origin` (`along`), with `tol`, its faces' largest tolerance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FollowedRound {
    /// A point on the new cylinder's axis.
    pub origin: Point3,
    /// The axis's unit direction, the old cylinder's.
    pub axis: Vec3,
    /// The new cylinder's radius.
    pub radius: f64,
    /// For each wall, `m` (from the axis to where the wall's drafted plane touches the
    /// cylinder) and `w` (along that plane, away from the tip), both unit and square to the axis.
    pub walls: [(Vec3, Vec3); 2],
    /// The round's extent along the axis from `origin`, low then high.
    pub along: (f64, f64),
    /// The largest tolerance of the round's faces.
    pub tol: f64,
}

/// Whether the faces `moved` of a drafted body `b` end where each round in `rounds` meets its
/// walls ([`FollowedRound`]), within the round's length along its axis: no vertex of a plane
/// among them on a wall's drafted plane lies past the line where the wall touches the new
/// cylinder, toward the round's tip, and no vertex of any other face among them on the new
/// cylinder lies past that line of the wall nearer it, down the wall. With `tol` the larger of
/// the vertex's own tolerance and the round's, a vertex counts as on the plane or the cylinder
/// within ten times `tol`, and as past a line by more than the larger of that and
/// `sqrt(2 r' tol)`: where the wall meets the cylinder they touch, so a vertex on both within
/// `tol` (a corner the local operation solves there) can lie that far along the wall from the
/// line, and passes; a wall run on by more (a lug, a dent) fails. A face the
/// draft moved that still stands beside the old line instead (a wall running on, across a
/// pocket whose floor lay on the line where the round began, to that old line: a flat lug out
/// of a round whose walls lean out, a flat dent in one whose walls lean in, bherbruck's
/// review of tangency-labs/solidcraft#34515, 12-25) fails it.
///
/// # Errors
///
/// Those of the topology reads.
pub fn walls_end_on_their_rounds(
    b: &Brep,
    moved: &[FaceId],
    rounds: &[FollowedRound],
) -> Result<bool> {
    use crate::surface::implicit::AnalyticSupport;
    use crate::topology::face::p4::vertices;
    for &f in moved {
        let on_plane = matches!(
            b.face(f)?.surface.as_ref().and_then(AnalyticSupport::of),
            Some(AnalyticSupport::Plane { .. })
        );
        for v in vertices(b, f, None, false, None)? {
            let p = b.vertex(v)?.point;
            let own = crate::topology::vertex::tolerance(b, v)?;
            for round in rounds {
                let tol = own.max(round.tol);
                let margin = 10.0 * tol;
                // along a wall, from the line where it touches the cylinder
                let along_wall = margin.max((2.0 * round.radius.abs() * tol).sqrt());
                let to = p - round.origin;
                let t = to.dot(round.axis);
                if !(t > round.along.0 + margin && t < round.along.1 - margin) {
                    continue;
                }
                // across the axis, from it
                let q = to - round.axis * t;
                let past = |(m, w): (Vec3, Vec3)| (q - m * round.radius).dot(w);
                if on_plane {
                    for wall in round.walls {
                        if (q.dot(wall.0) - round.radius).abs() <= margin
                            && past(wall) < -along_wall
                        {
                            return Ok(false);
                        }
                    }
                } else if (q.length() - round.radius).abs() <= margin {
                    let [a, c] = round.walls;
                    let near = |(m, _): (Vec3, Vec3)| (q - m * round.radius).length();
                    let wall = if near(a) <= near(c) { a } else { c };
                    if past(wall) > along_wall {
                        return Ok(false);
                    }
                }
            }
        }
    }
    Ok(true)
}

/// The surfaces round `round` on `cylinder` takes when its two walls among `picked` are drafted
/// to `drafted` along `pull` ([`full_round_followers`]), or `None` when it is no follower; a
/// round a hole through its tip holds ([`holes_fit`]) puts its faces in `held`.
#[allow(
    clippy::too_many_arguments,
    reason = "the rounds a tip hole holds are gathered on the way, for full_round_outcomes"
)]
fn follow_round(
    k: &Kernel,
    b: &Brep,
    picked: &[FaceId],
    drafted: &[Surface],
    pull: Vec3,
    cylinder: &Cylinder,
    round: &[Piece<'_>],
    held: &mut Vec<FaceId>,
) -> Result<Option<(Grown, FollowedRound)>> {
    use crate::surface::implicit::AnalyticSupport;
    use crate::topology::face::p4::vertices;
    use crate::topology::topology_traverser::face_edges;
    let plane_of = |s: &Surface| match AnalyticSupport::of(s) {
        Some(AnalyticSupport::Plane { placement, .. }) => placement
            .x_axis()
            .cross(placement.y_axis())
            .length_and_unit()
            .map(|(_, n)| (placement.origin(), n)),
        _ => None,
    };
    let (a0, axis, radius) = (cylinder.origin, cylinder.axis, cylinder.radius);
    // the round's edges, its tolerance and its length along the axis
    let mut edges = Vec::new();
    let mut tol = 0.0_f64;
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for &(f, _, t) in round {
        edges.extend(face_edges(b, f)?);
        tol = tol.max(t);
        for v in vertices(b, f, None, false, None)? {
            let h = (b.vertex(v)?.point - a0).dot(axis);
            low = low.min(h);
            high = high.max(h);
        }
    }
    let length = high - low;
    // its tip, a line along the axis, square to the pull
    if !(length.is_finite() && axis.dot(pull).abs() * length <= tol) {
        return Ok(None);
    }
    // (how far along the pull the wall lies from the axis, its unit direction from the axis,
    // the new plane)
    let mut walls: Vec<(f64, Vec3, Point3, Vec3)> = Vec::new();
    for (i, &p) in picked.iter().enumerate() {
        let Some((o, n)) = b.face(p)?.surface.as_ref().and_then(plane_of) else {
            continue;
        };
        let mut shared_tol = None::<f64>;
        for e in face_edges(b, p)? {
            if edges.contains(&e) {
                let t = crate::topology::edge::tolerance(b, e)?;
                shared_tol = Some(shared_tol.map_or(t, |m| m.max(t)));
            }
        }
        let Some(shared_tol) = shared_tol else {
            continue;
        };
        let height = (o - a0).dot(n);
        if n.dot(axis).abs() * length > shared_tol || (height.abs() - radius).abs() > shared_tol {
            continue;
        }
        let Some((no, nn)) = drafted.get(i).and_then(plane_of) else {
            return Ok(None);
        };
        // a drafted wall that leaves the axis is tangent to no cylinder about it
        if nn.dot(axis).abs() * length > shared_tol {
            return Ok(None);
        }
        // the vertex farthest along the pull from the axis, either way
        let mut along = 0.0_f64;
        for v in vertices(b, p, None, false, None)? {
            let h = (b.vertex(v)?.point - a0).dot(pull);
            if h.abs() > along.abs() {
                along = h;
            }
        }
        walls.push((along, n * height.signum(), no, nn));
    }
    let [(s1, d1, o1, n1), (s2, d2, o2, n2)] = walls[..] else {
        return Ok(None);
    };
    // one wall each side of the axis, both on one side along the pull
    if d1.dot(d2) >= 0.0 || s1 * s2 <= 0.0 {
        return Ok(None);
    }
    // the tip faces away from the walls
    let e1 = if s1 < 0.0 { pull } else { pull * -1.0 };
    let e2 = axis.cross(e1);
    // each drafted wall's normal facing away from the axis as its wall did (`d`, its direction
    // from the axis), not by the side of the drafted plane the axis lies on, which flips once the
    // wall is drafted past the axis; and its row of the system
    let away = |d: Vec3, n: Vec3| if n.dot(d) < 0.0 { n * -1.0 } else { n };
    let row = |o: Point3, n: Vec3| ([e1.dot(n), e2.dot(n), 1.0], (o - a0).dot(n));
    let (m1, m2) = (away(d1, n1), away(d2, n2));
    let (r1, b1) = row(o1, m1);
    let (r2, b2) = row(o2, m2);
    let m = [r1, r2, [1.0, 0.0, 1.0]];
    let rhs = [b1, b2, radius];
    let det3 = |m: &[[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det3(&m);
    let solve = |c: usize| {
        let mut mc = m;
        for (row, value) in mc.iter_mut().zip(rhs) {
            if let Some(entry) = row.get_mut(c) {
                *entry = value;
            }
        }
        det3(&mc) / d
    };
    let (x, y, grown_radius) = (solve(0), solve(1), solve(2));
    if !(grown_radius > 0.0 && grown_radius.is_finite() && x.is_finite() && y.is_finite()) {
        return Ok(None);
    }
    if !holes_fit(
        b,
        picked,
        drafted,
        pull,
        round,
        (a0, e1, e2),
        (x, y, grown_radius),
        (m1, m2),
        tol,
    )? {
        held.extend(round.iter().map(|&(f, ..)| f));
        return Ok(None);
    }
    let mut moved = Axis2Placement::IDENTITY;
    moved.translate(e1 * x + e2 * y);
    // every face of the round, each from its own surface, offset along its net's normal: the
    // net's proved sense (its normal against the direction away from the axis) says whether
    // that grows the radius or shrinks it
    let mut grown_faces = Vec::new();
    for &(f, own, tol) in round {
        let SurfaceKind::Cone(c) = own.kind() else {
            return Ok(None);
        };
        let at = &c.rev.position;
        let Some(sense) = net_sense(c.rev.base(), at.origin(), at.x_axis(), at.y_axis())? else {
            return Ok(None);
        };
        let Some(mut grown) = own.create_offset_surface(k, sense * (grown_radius - radius), tol)?
        else {
            return Ok(None);
        };
        // the round follows on the cylinder it was solved for or not at all
        let on_it = matches!(
            AnalyticSupport::of(&grown),
            Some(AnalyticSupport::Cylinder { radius: got, .. }) if (got - grown_radius).abs() <= tol
        );
        if !on_it {
            return Ok(None);
        }
        grown.transform(k, &moved, None)?;
        grown_faces.push((f, grown));
    }
    // each wall's line on the new cylinder, and the way down the wall from it
    let down = |m: Vec3| {
        let w = axis.cross(m);
        if w.dot(e1) > 0.0 {
            w * -1.0
        } else {
            w
        }
    };
    let line = FollowedRound {
        origin: a0 + e1 * x + e2 * y,
        axis,
        radius: grown_radius,
        walls: [(m1, down(m1)), (m2, down(m2))],
        along: (low, high),
        tol,
    };
    Ok(Some((grown_faces, line)))
}

/// Whether every hole through the tip of `round` (a face across one of its edges, not one of
/// its pieces nor a wall, on a cylinder or cone whose axis runs along `pull`) stays inside the
/// new round, between its tangent lines: across the round's axis, in the section's frame
/// (`a0`, `e1`, `e2`) of [`follow_round`], the hole's axis at `c` and its largest radius `ρ`
/// over the new round's reach along the pull (at its tangent lines and its tip, the ends of a
/// cone's linear radius) span `c ± ρ`, which must lie within the tangent points'
/// `y + r' (m·e2)` (`y` the new axis across, `r'` its radius, `m` each drafted wall's normal
/// away from the axis), by more than `tol`. A wider hole would have to break out through the
/// drafted walls as the round moves, which the local operation does not build: the round is
/// then no follower, and the draft builds as it would without it. A hole that is picked is
/// read on its drafted surface (`drafted[i]` is `picked[i]`'s). Any other neighbour is left
/// to the draft.
///
/// # Errors
///
/// Those of the topology reads.
#[allow(
    clippy::too_many_arguments,
    reason = "the round, its walls' drafted surfaces and the solved section, as follow_round has them"
)]
fn holes_fit(
    b: &Brep,
    picked: &[FaceId],
    drafted: &[Surface],
    pull: Vec3,
    round: &[Piece<'_>],
    (a0, e1, e2): (Point3, Vec3, Vec3),
    (x, y, grown_radius): (f64, f64, f64),
    (m1, m2): (Vec3, Vec3),
    tol: f64,
) -> Result<bool> {
    use crate::surface::implicit::AnalyticSupport;
    use crate::topology::topology_traverser::face_edges;
    let (t1, t2) = (y + grown_radius * m1.dot(e2), y + grown_radius * m2.dot(e2));
    let (low, high) = (t1.min(t2), t1.max(t2));
    // where the new round reaches along the pull: its two tangent lines and its tip
    let at =
        |m: Vec3| a0 + e1 * (x + grown_radius * m.dot(e1)) + e2 * (y + grown_radius * m.dot(e2));
    let reach = [at(m1), at(m2), a0 + e1 * (x + grown_radius) + e2 * y];
    for &(f, ..) in round {
        for e in face_edges(b, f)? {
            for g in crate::topology::edge::faces(b, e, None)? {
                if round.iter().any(|&(r, ..)| r == g) {
                    continue;
                }
                let surface = match picked.iter().position(|&p| p == g) {
                    Some(i) => drafted.get(i),
                    None => b.face(g)?.surface.as_ref(),
                };
                let Some(support) = surface.and_then(AnalyticSupport::of) else {
                    continue;
                };
                let (placement, base, slope) = match support {
                    AnalyticSupport::Cylinder { placement, radius } => (placement, radius, 0.0),
                    AnalyticSupport::Cone {
                        placement,
                        base_radius,
                        semi_angle_deg,
                    } => (
                        placement,
                        base_radius,
                        det::tan(semi_angle_deg.to_radians()),
                    ),
                    _ => continue,
                };
                let Some((_, u)) = placement
                    .x_axis()
                    .cross(placement.y_axis())
                    .length_and_unit()
                else {
                    continue;
                };
                // a hole along the pull: its axis's tilt off it, over the round's diameter
                if u.cross(pull).length() * 2.0 * grown_radius > tol {
                    continue;
                }
                let o = placement.origin();
                let c = (o - a0).dot(e2);
                let rho = reach
                    .iter()
                    .map(|&p| base + (p - o).dot(u) * slope)
                    .fold(f64::NEG_INFINITY, f64::max);
                if !(c - rho > low + tol && c + rho < high - tol) {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Point2;
    use crate::primitive::api_primitives::{create_box, create_cylinder, create_sphere};
    use crate::query::api_queries::face_bounding_box;
    use crate::surface::procedural_blend::convert::{draft_rebuild, draft_to_record};
    use crate::topology::brep::p1 as brep_p1;

    const THETA: f64 = 5.0 * core::f64::consts::PI / 180.0;
    /// A draft steep enough to reach past a pocket's floor into the empty pocket behind it.
    const THIRTY: f64 = 30.0 * core::f64::consts::PI / 180.0;

    /// The face of `b` whose tight box is flat at `x = at` (`axis` 0), `y = at` (1) or
    /// `z = at` (2).
    fn flat_face(k: &Kernel, b: &Brep, axis: usize, at: f64) -> FaceId {
        brep_p1::faces(b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let bx = face_bounding_box(k, b, f, true).unwrap();
                let c = |p: Point3| [p.x, p.y, p.z][axis];
                (c(bx.min()) - at).abs() < 1e-9 && (c(bx.max()) - at).abs() < 1e-9
            })
            .unwrap()
    }

    /// The face of `b` that is no plane.
    fn curved_face(k: &Kernel, b: &Brep) -> FaceId {
        brep_p1::faces(b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                !matches!(
                    b.face(f)
                        .unwrap()
                        .surface
                        .as_ref()
                        .unwrap()
                        .kind_with_nurb(k)
                        .unwrap(),
                    SurfaceKind::Plane(_)
                )
            })
            .unwrap()
    }

    fn on(k: &Kernel, s: &Surface, a: &Implicit) -> bool {
        lies_on(&as_b_spline(k, s).unwrap().unwrap(), a).unwrap()
    }

    fn up() -> Draft {
        Draft::new(Point3::ZERO, Vec3::Z, Vec3::Z, THETA).unwrap()
    }

    /// #29728: two cubic pieces on knots (0 x4, 1 x3, 2 x4), so the joint is point 3, with
    /// spans 1 and 1: `a = b = 1/2`, `N = 1 + 1/4 + 1/4 = 3/2`. The points run along x with
    /// point 4 raised `h` in y, so `e = P3 - (P2 + P4)/2 = (0, -h/2, 0)`. Point 2 moves by
    /// `a e / N = e / 3`, point 3 by `-e / N = -2e/3` and point 4 by `e / 3`, giving y values
    /// `-h/6`, `h/3` and `5h/6`. That makes point 3 the middle of 2 and 4, tangent continuous.
    /// The second column is the first raised 10 in z and moves alike. A raise of 1 (a
    /// corner: it would move 1/3) is past a limit of 1e-6 and stays.
    #[test]
    fn a_drafted_walls_kinked_joint_is_made_tangent_continuous() {
        let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0];
        let net = |h: f64| -> Vec<Vec<CPoint>> {
            (0..7)
                .map(|i| {
                    let x = f64::from(i);
                    let y = if i == 4 { h } else { 0.0 };
                    vec![CPoint::new(x, y, 0.0, NOW), CPoint::new(x, y, 10.0, NOW)]
                })
                .collect()
        };
        let h = 3e-7;
        let mut rows = net(h);
        assert!(smooth_joints(&mut rows, &knots, 3, 1e-6));
        for (i, y) in [(2, -h / 6.0), (3, h / 3.0), (4, 5.0 * h / 6.0)] {
            for (c, z) in [(0, 0.0), (1, 10.0)] {
                let p = rows[i][c];
                assert!(
                    (p.y - y).abs() <= 1e-20,
                    "point {i}, column {c}: {} vs {y}",
                    p.y
                );
                assert_eq!((p.x, p.z), (net(h)[i][c].x, z));
            }
        }
        for ((before, at), after) in rows[2].iter().zip(&rows[3]).zip(&rows[4]) {
            let mid = 0.5 * (before.y + after.y);
            assert!((at.y - mid).abs() <= 1e-20);
        }
        // the other points, off the joint, are untouched
        for i in [0, 1, 5, 6] {
            assert_eq!(rows[i], net(h)[i]);
        }

        let mut corner = net(1.0);
        assert!(!smooth_joints(&mut corner, &knots, 3, 1e-6));
        assert_eq!(corner, net(1.0));
    }

    /// #28777 (review): a wall whose section is a circle's arc, kept as a spline. Its offsets are
    /// the turned ones, rational, so the drafted wall is rational too: drafted 5 degrees about
    /// `z = 0`, the quarter cylinder of radius 10 is the cone of radius `10 - z tan 5 degrees`,
    /// and narrows to either side of the neutral plane alike.
    #[test]
    fn a_spline_quarter_cylinder_drafts_to_its_cone() {
        let k = Kernel::default();
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let row = |x: f64, y: f64, w: f64| {
            vec![
                CPoint::new(x * w, y * w, 0.0, w),
                CPoint::new(x * w, y * w, 20.0 * w, w),
            ]
        };
        let net = Nurb::new(
            vec![row(10.0, 0.0, 1.0), row(10.0, 10.0, w), row(0.0, 10.0, 1.0)],
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        for swapped in [false, true] {
            let mut net = net.clone();
            if swapped {
                net.swap_uv();
            }
            let source = Surface::from(BSplineSurface::from_nurb(net, false));
            // the net's normal is outward, its transpose's inward
            let wall = drafted_extrusion(&k, &source, !swapped, &up())
                .unwrap()
                .unwrap();
            let definition = DraftDefinition::create(&k, &source, !swapped, up()).unwrap();
            assert!(definition.recertify(&k, &wall).unwrap() <= wall_target(&k));
            let form = as_b_spline(&k, &wall).unwrap().unwrap();
            for i in 0..=8 {
                for j in 0..=4 {
                    let (s, t) = (f64::from(i) / 8.0, f64::from(j) / 4.0);
                    let (u, v) = if swapped { (t, s) } else { (s, t) };
                    let p = form.evaluate_point(Point2::new(u, v)).unwrap();
                    let want = 10.0 - p.z * det::tan(THETA);
                    let got = det::hypot(p.x, p.y);
                    assert!((got - want).abs() <= wall_target(&k), "{got} vs {want}");
                    assert!((p.z - 20.0 * t).abs() <= 1e-12);
                }
            }
        }
    }

    #[test]
    fn hostile_directions_are_refused() {
        for (n, p) in [
            (Vec3::ZERO, Vec3::Z),
            (Vec3::Z, Vec3::new(1e-13, 0.0, 0.0)),
            (Vec3::new(f64::NAN, 0.0, 1.0), Vec3::Z),
        ] {
            assert!(matches!(
                Draft::new(Point3::ZERO, n, p, THETA),
                Err(SolidError::InvalidInput { .. })
            ));
        }
        assert!(Draft::new(Point3::ZERO, Vec3::Z, Vec3::Z, f64::INFINITY).is_err());
        // made unit
        let d = Draft::new(
            Point3::ZERO,
            Vec3::new(0.0, 0.0, 3.0),
            Vec3::new(0.0, 0.0, 2.0),
            THETA,
        )
        .unwrap();
        assert_eq!((d.neutral_normal(), d.pull()), (Vec3::Z, Vec3::Z));
    }

    /// A box side drafted 5 degrees about the bottom, pulled up: the plane through its line
    /// on the bottom, x = 10 - z tan 5 degrees, a plane kept as its definition at bound 0.
    #[test]
    fn a_side_turns_about_its_line_on_the_neutral_plane() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let f = flat_face(&k, &b, 0, 10.0);
        let s = draft_surface(&k, &b, f, &up()).unwrap().unwrap();
        assert!(matches!(s.kind(), SurfaceKind::Plane(_)));
        let expected = Implicit::Plane {
            origin: Point3::new(10.0, 0.0, 0.0),
            normal: Vec3::new(det::cos(THETA), 0.0, det::sin(THETA)),
        };
        assert!(on(&k, &s, &expected));
        // (a plane off by a micron is not it)
        assert!(!on(
            &k,
            &s,
            &Implicit::Plane {
                origin: Point3::new(10.001, 0.0, 0.0),
                normal: Vec3::new(det::cos(THETA), 0.0, det::sin(THETA))
            }
        ));
        let blend = s.procedural_blend().unwrap();
        assert!(blend.draft().is_some());
        assert_eq!(blend.bound(), 0.0);
        assert_eq!(blend.recertify(&k).unwrap(), 0.0);
    }

    /// A side that already leans gets the draft angle added to its lean, as a cone gets it
    /// added to its half-angle. The plane through (10, 0, 0) leaning 30 degrees,
    /// n = (cos 30, 0, sin 30), drafted 5 degrees pulled up about the bottom: its hinge is the
    /// line x = 10 on the bottom, square to the pull, so it turns by 5 degrees to
    /// (cos 35, 0, sin 35). With the pull and the neutral plane oblique, the turned normal
    /// still meets the pull at sin(lean + 5 degrees), stays square to the hinge, and the hinge
    /// lies on both planes. Leaning 30 degrees and drafted 60 more tips it past square to the
    /// pull, refused naming the largest draft that keeps it below, just under 60 degrees,
    /// which the face turns by. A draft 1e-8 radians short of square turns by exactly the angle asked:
    /// the turn inverts no sine, so it keeps its resolution there. About the oblique pull an
    /// 80 degree draft is past what the hinge allows, refused naming the largest the face can
    /// turn by, which it turns by, meeting the pull at sin(lean + largest).
    #[test]
    fn a_side_that_already_leans_turns_by_the_draft_angle_more() {
        let lean = 30.0 * core::f64::consts::PI / 180.0;
        let n = Vec3::new(det::cos(lean), 0.0, det::sin(lean));
        let origin = Point3::new(10.0, 0.0, 0.0);
        let turned =
            |d: &definition::PlaneDraft| n * det::cos(d.turn) + d.axis.cross(n) * det::sin(d.turn);

        let d = plane_draft(origin, n, &up()).unwrap();
        assert!((d.turn - THETA).abs() < 1e-14, "{}", d.turn);
        let want = Vec3::new(det::cos(lean + THETA), 0.0, det::sin(lean + THETA));
        assert!((turned(&d) - want).length() < 1e-14);
        assert!((d.hinge - origin).length() < 1e-12);

        let oblique = Draft::new(
            Point3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 0.2, 1.0),
            Vec3::new(0.0, 0.3, 1.0),
            THETA,
        )
        .unwrap();
        let d = plane_draft(origin, n, &oblique).unwrap();
        let p = oblique.pull();
        let target = det::sin(det::asin(n.dot(p)) + THETA);
        assert!((turned(&d).dot(p) - target).abs() < 1e-14);
        assert!(turned(&d).dot(d.axis).abs() < 1e-15);
        assert!((d.hinge - origin).dot(n).abs() < 1e-12);
        let on_neutral = (d.hinge - oblique.neutral_origin()).dot(oblique.neutral_normal());
        assert!(on_neutral.abs() < 1e-12);

        let up_by = |angle: f64| Draft::new(Point3::ZERO, Vec3::Z, Vec3::Z, angle).unwrap();
        let sixty = core::f64::consts::FRAC_PI_3;
        let Err(DraftRefusal::LeanPastSquare { largest }) = plane_draft(origin, n, &up_by(sixty))
        else {
            panic!("a 30 degree side drafted 60 more is past square")
        };
        assert!(largest < sixty && sixty - largest < 1e-14, "{largest}");
        assert!(plane_draft(origin, n, &up_by(largest)).is_ok());

        let short = core::f64::consts::FRAC_PI_3 - 1e-8;
        let d = plane_draft(origin, n, &up_by(short)).unwrap();
        assert!((d.turn - short).abs() < 1e-15, "{} {}", d.turn, short);

        let oblique_by = |angle: f64| {
            Draft::new(
                Point3::new(0.0, 0.0, 1.0),
                Vec3::new(0.0, 0.2, 1.0),
                Vec3::new(0.0, 0.3, 1.0),
                angle,
            )
            .unwrap()
        };
        let eighty = 80.0 * core::f64::consts::PI / 180.0;
        let Err(DraftRefusal::AngleBeyondHinge { largest }) =
            plane_draft(origin, n, &oblique_by(eighty))
        else {
            panic!("80 degrees more is past the oblique hinge")
        };
        assert!(largest > 0.0 && largest < eighty, "{largest}");
        let d = plane_draft(origin, n, &oblique_by(largest)).unwrap();
        let target = det::sin(det::asin(n.dot(p)) + largest);
        assert!((turned(&d).dot(p) - target).abs() < 1e-12);
        assert!(plane_draft(origin, n, &oblique_by(largest + 1e-9)).is_err());
    }

    /// The neutral plane oblique to the pull: the hinge is the line where the face's plane
    /// meets it, x = 10 and 0.6 y + 0.8 z = 0, and the normal turns towards N's part in the
    /// face's plane, (0, 0.6, 0.8): the plane through (10, 0, 0) with normal
    /// (cos t, 0.6 sin t, 0.8 sin t). SolidCraft's hinge (the face's interior point moved along
    /// the pull onto the neutral plane, about n x p) gives the plane
    /// cos t (x - 10) + sin t (z + 0.75 y) = 0 through an interior point at height y: a
    /// different plane for every y.
    #[test]
    fn an_oblique_neutral_plane_hinges_on_its_trace() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let f = flat_face(&k, &b, 0, 10.0);
        let draft = Draft::new(Point3::ZERO, Vec3::new(0.0, 0.6, 0.8), Vec3::Z, THETA).unwrap();
        let s = draft_surface(&k, &b, f, &draft).unwrap().unwrap();
        // the hinge x = 10, 0.6 y + 0.8 z = 0 makes alpha with the pull, sin alpha = 0.8; the
        // face turns by phi, sin phi = sin t / 0.8, about it, to the normal
        // (cos phi, 0.6 sin phi, 0.8 sin phi): its component along the pull is sin t, so the
        // face is at exactly t to the pull
        let sp = det::sin(THETA) / 0.8;
        let cp = (1.0 - sp * sp).sqrt();
        let drafted = Vec3::new(cp, 0.6 * sp, 0.8 * sp);
        assert!((drafted.dot(Vec3::Z) - det::sin(THETA)).abs() < 1e-15);
        assert!(on(
            &k,
            &s,
            &Implicit::Plane {
                origin: Point3::new(10.0, 0.0, 0.0),
                normal: drafted
            }
        ));
        // turned by t about the hinge instead, the face would be at asin(0.8 sin t), 4 degrees
        let (c, sn) = (det::cos(THETA), det::sin(THETA));
        assert!(!on(
            &k,
            &s,
            &Implicit::Plane {
                origin: Point3::new(10.0, 0.0, 0.0),
                normal: Vec3::new(c, 0.6 * sn, 0.8 * sn)
            }
        ));
        // SolidCraft's: the plane's offset at the origin depends on the interior point
        let old = |y: f64| {
            let inside = Point3::new(10.0, y, 5.0);
            let big_n = draft.neutral_normal();
            let hinge =
                inside + Vec3::Z * ((Point3::ZERO - inside).dot(big_n) / Vec3::Z.dot(big_n));
            let normal = Vec3::new(c, 0.0, sn);
            normal.dot(Point3::ZERO - hinge)
        };
        assert!(
            (old(2.0) - old(8.0)).abs() > 0.1,
            "{} {}",
            old(2.0),
            old(8.0)
        );
    }

    #[test]
    fn a_face_that_is_no_side_is_refused() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let top = flat_face(&k, &b, 2, 10.0);
        assert_eq!(
            draft_surface(&k, &b, top, &up()).unwrap().unwrap_err(),
            DraftRefusal::PlaneAcrossPull
        );
        let side = flat_face(&k, &b, 0, 10.0);
        let flat = Draft::new(Point3::ZERO, Vec3::X, Vec3::Z, THETA).unwrap();
        assert_eq!(
            draft_surface(&k, &b, side, &flat).unwrap().unwrap_err(),
            DraftRefusal::PullInNeutralPlane
        );
        // a side parallel to the neutral plane, the pull a hair off it: no hinge
        let parallel = Draft::new(Point3::ZERO, Vec3::X, Vec3::new(1e-7, 0.0, 1.0), THETA).unwrap();
        assert_eq!(
            draft_surface(&k, &b, side, &parallel).unwrap().unwrap_err(),
            DraftRefusal::PlaneParallelToNeutral
        );
        let ball = create_sphere(&mut k, Point3::ZERO, 5.0).unwrap();
        let f = brep_p1::faces(&ball, None).unwrap()[0];
        assert_eq!(
            draft_surface(&k, &ball, f, &up()).unwrap().unwrap_err(),
            DraftRefusal::NotPlaneOrCone
        );
    }

    /// A pin (the cylinder r 5 about z) drafted 5 degrees about its bottom: the cone of
    /// radius 5 - z tan 5 degrees; a hole (the same surface looked at from its axis) grows,
    /// 5 + z tan 5 degrees.
    #[test]
    fn a_pin_narrows_and_a_hole_widens() {
        let mut k = Kernel::default();
        let b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
        let f = curved_face(&k, &b);
        let s = draft_surface(&k, &b, f, &up()).unwrap().unwrap();
        assert!(matches!(s.kind(), SurfaceKind::Cone(_)));
        let cone = |t: f64| Implicit::Cone {
            origin: Point3::ZERO,
            axis: Vec3::Z,
            radius: 5.0,
            tan_angle: t,
        };
        assert!(on(&k, &s, &cone(-det::tan(THETA))));
        assert!(!on(&k, &s, &cone(det::tan(THETA))));
        assert_eq!(s.procedural_blend().unwrap().recertify(&k).unwrap(), 0.0);
        let SurfaceKind::Cone(c) = b
            .face(f)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .kind_with_nurb(&k)
            .unwrap()
        else {
            panic!()
        };
        let outward = b
            .faceuse(outer_faceuse(&b, f).unwrap().unwrap())
            .unwrap()
            .orientation
            == OrientType::Same;
        let hole = Surface::from(c.drafted_about_plane(&k, !outward, &up()).unwrap().unwrap());
        assert!(on(&k, &hole, &cone(det::tan(THETA))));
    }

    /// Radial drafting preserves the source axis and the angular frame. Re-fitting
    /// the two end circles can perturb that frame and lose exact coaxiality.
    #[test]
    fn a_drafted_cylinder_keeps_its_source_axis() {
        use crate::geom::expansion as exact;
        let mut k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let b = create_cylinder(&mut k, Point3::ZERO, 10.0, 20.0).unwrap();
        let f = curved_face(&k, &b);
        let SurfaceKind::Cone(source) = b.face(f).unwrap().surface.as_ref().unwrap().kind() else {
            panic!("cylinder")
        };
        let frame = source.canonical().origin;
        for pull in [Vec3::Z, -Vec3::Z] {
            for degrees in [3.0_f64, 5.0] {
                let draft = Draft::new(
                    Point3::new(0.0, 0.0, 10.0),
                    Vec3::Z,
                    pull,
                    degrees.to_radians(),
                )
                .unwrap();
                let s = draft_surface(&k, &b, f, &draft).unwrap().unwrap();
                let SurfaceKind::Cone(cone) = s.kind() else {
                    panic!("drafted cone")
                };
                let placement = cone.canonical().origin;
                assert_eq!(placement.x_axis(), frame.x_axis());
                assert_eq!(placement.y_axis(), frame.y_axis());
                let axis = frame.x_axis().cross(frame.y_axis());
                let was = exact::cross(frame.origin(), axis).unwrap();
                let now = exact::cross(placement.origin(), axis).unwrap();
                for (a, c) in was.iter().zip(&now) {
                    assert!(
                        exact::is_zero(&exact::sub(a, c)),
                        "pull={pull:?}, angle={degrees}: {placement:?} vs {frame:?}"
                    );
                }
                assert_eq!(s.procedural_blend().unwrap().recertify(&k).unwrap(), 0.0);
            }
        }
    }

    /// A frustum r 10 at its base to 8 at its top, 20 tall, drafted 5 degrees about its base:
    /// its generators turn 5 degrees more, radius 10 + z tan(atan(-0.1) - 5 degrees).
    #[test]
    fn a_cone_about_the_pull_turns_its_generators() {
        let mut k = Kernel::default();
        let b =
            crate::primitive::api_primitives::create_cone(&mut k, Point3::ZERO, 10.0, 8.0, 20.0)
                .unwrap();
        let f = curved_face(&k, &b);
        let s = draft_surface(&k, &b, f, &up()).unwrap().unwrap();
        let t = det::tan(det::atan(-0.1_f64) - THETA);
        assert!(on(
            &k,
            &s,
            &Implicit::Cone {
                origin: Point3::ZERO,
                axis: Vec3::Z,
                radius: 10.0,
                tan_angle: t
            }
        ));
        assert_eq!(s.procedural_blend().unwrap().recertify(&k).unwrap(), 0.0);
        // Cancelling the source slope gives a zero-angle cone on the same axis;
        // its analytic label must agree with the cylinder-shaped edited net.
        let SurfaceKind::Cone(source) = b.face(f).unwrap().surface.as_ref().unwrap().kind() else {
            panic!("cone")
        };
        let cancel = Draft::new(
            Point3::ZERO,
            Vec3::Z,
            Vec3::Z,
            det::atan(source.tan_semi_angle()),
        )
        .unwrap();
        let straight = draft_surface(&k, &b, f, &cancel).unwrap().unwrap();
        assert!(on(
            &k,
            &straight,
            &Implicit::Cone {
                origin: Point3::ZERO,
                axis: Vec3::Z,
                radius: 10.0,
                tan_angle: 0.0,
            }
        ));
        assert_eq!(
            straight.procedural_blend().unwrap().recertify(&k).unwrap(),
            0.0
        );
    }

    /// A cone of radius 10 at z = 0 and 5 at z = 10 has its apex at z = 20: about the planes
    /// z = 25 and z = 21 its radius is -2.5 and -0.5, so neither has a hinge circle. The
    /// refusal says so, apart from a cone that closes within the face's span. The plane
    /// through the apex itself is left out: there the radius is 0 only up to rounding, and
    /// its sign differs between platforms.
    #[test]
    fn a_cone_about_a_plane_at_or_past_its_apex_is_refused_as_such() {
        let mut k = Kernel::default();
        let b =
            crate::primitive::api_primitives::create_cone(&mut k, Point3::ZERO, 10.0, 5.0, 10.0)
                .unwrap();
        let f = curved_face(&k, &b);
        for height in [25.0, 21.0] {
            let past = Draft::new(Point3::new(0.0, 0.0, height), Vec3::Z, Vec3::Z, THETA).unwrap();
            assert_eq!(
                draft_surface(&k, &b, f, &past).unwrap().unwrap_err(),
                DraftRefusal::NeutralPlanePastApex
            );
        }
        let below = Draft::new(Point3::new(0.0, 0.0, 15.0), Vec3::Z, Vec3::Z, THETA).unwrap();
        assert!(draft_surface(&k, &b, f, &below).unwrap().is_ok());
    }

    /// #22807: an R 10, height 100 cylinder drafted 6 degrees about its base closes to a point at
    /// z = 10 / tan(6 deg) ~ 95.14 < 100, so it is refused as `DraftRefusal::ConeCloses`; 5 degrees
    /// stays open past the top (apex at ~114.3) and succeeds.
    #[test]
    fn a_cylinder_that_closes_before_its_top_is_refused_as_cone_closes() {
        let mut k = Kernel::default();
        let b = create_cylinder(&mut k, Point3::ZERO, 10.0, 100.0).unwrap();
        let f = curved_face(&k, &b);
        let steep = Draft::new(Point3::ZERO, Vec3::Z, Vec3::Z, 6.0_f64.to_radians()).unwrap();
        assert_eq!(
            draft_surface(&k, &b, f, &steep).unwrap().unwrap_err(),
            DraftRefusal::ConeCloses
        );
        let open = Draft::new(Point3::ZERO, Vec3::Z, Vec3::Z, 5.0_f64.to_radians()).unwrap();
        assert!(draft_surface(&k, &b, f, &open).unwrap().is_ok());
    }

    #[test]
    fn a_cylinder_off_the_pull_is_refused() {
        let mut k = Kernel::default();
        let b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
        let f = curved_face(&k, &b);
        let sideways = Draft::new(Point3::ZERO, Vec3::X, Vec3::X, THETA).unwrap();
        assert_eq!(
            draft_surface(&k, &b, f, &sideways).unwrap().unwrap_err(),
            DraftRefusal::AxisNotAlongPull
        );
        let lying = Draft::new(Point3::ZERO, Vec3::X, Vec3::Z, THETA).unwrap();
        assert_eq!(
            draft_surface(&k, &b, f, &lying).unwrap().unwrap_err(),
            DraftRefusal::AxisInNeutralPlane
        );
    }

    /// A definition that is not the net's (another angle) does not certify it; the net and
    /// its definition moved together still do.
    #[test]
    fn a_moved_input_is_refused_and_a_moved_draft_certifies() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let f = flat_face(&k, &b, 0, 10.0);
        let mut s = draft_surface(&k, &b, f, &up()).unwrap().unwrap();
        let src = b.face(f).unwrap().surface.as_ref().unwrap();
        let other = DraftDefinition::create(
            &k,
            src,
            true,
            Draft::new(Point3::ZERO, Vec3::Z, Vec3::Z, 2.0 * THETA).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            other.recertify(&k, &s),
            Err(SolidError::InvalidInput { .. })
        ));
        let moved = DraftDefinition::create(
            &k,
            src,
            true,
            Draft::new(Point3::new(0.0, 0.0, 1.0), Vec3::Z, Vec3::Z, THETA).unwrap(),
        )
        .unwrap();
        assert!(moved.recertify(&k, &s).is_err());
        let mut turn = Axis2Placement::IDENTITY;
        turn.rotate_about_axis_at_point(0.7, Point3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 0.6, 0.8));
        s.transform(&k, &turn, None).unwrap();
        assert_eq!(s.procedural_blend().unwrap().recertify(&k).unwrap(), 0.0);
    }

    /// The sense proved on the net's corners is the kernel's own normal's: the sign of the
    /// direction away from the axis against the evaluated normal, in the middle of the
    /// domain, for cylinders, frustums and a cone to its apex (a corner with no derivative),
    /// each with its parameters swapped and its linear direction reversed, about a tilted
    /// frame off the origin.
    #[test]
    fn the_proved_sense_is_the_evaluated_normals() {
        use crate::nurbs::knots::Side;
        let k = Kernel::default();
        let tilted = Axis2Placement::new(
            Point3::new(3.0, -2.0, 7.0),
            Vec3::new(0.6, 0.8, 0.0),
            Vec3::new(-0.48, 0.36, 0.8),
        );
        let mut checked = 0;
        for frame in [Axis2Placement::IDENTITY, tilted] {
            for (bot, top) in [(5.0, 5.0), (10.0, 8.0), (4.0, 9.0), (6.0, 0.0)] {
                for swap in [false, true] {
                    for inside in [false, true] {
                        let cone = Cone::create_canonical(&k, &frame, bot, top, 10.0, swap, inside)
                            .unwrap();
                        let axis = cone.canonical().origin;
                        let z = axis.x_axis().cross(axis.y_axis());
                        let surf = Surface::from(cone.clone());
                        let uv = surf
                            .natural_uv_domain_with_nurb(&k)
                            .unwrap()
                            .evaluate(0.5, 0.5);
                        let x = surf.evaluate_point(&k, uv).unwrap();
                        let n = surf
                            .evaluate_normal(&k, uv, Side::Left, Side::Left)
                            .unwrap();
                        let d = x - axis.origin();
                        let radial = d - z * (d.dot(z) / z.dot(z));
                        let proved =
                            net_sense(cone.rev.base(), axis.origin(), axis.x_axis(), axis.y_axis())
                                .unwrap();
                        assert_eq!(
                            proved,
                            Some(radial.dot(n).signum()),
                            "{bot} {top} swap {swap} inside {inside}"
                        );
                        checked += 1;
                    }
                }
            }
        }
        assert_eq!(checked, 32);
    }

    /// A full round's follower offsets each face by its net's proved sense times the change of
    /// radius: the offset runs along the net's normal, so that sense is what turns it into a
    /// radius. Cylinders of radius 5 with their parameters swapped or not and inside out or
    /// not, about a tilted frame off the origin, each grown and shrunk by 1.5.
    #[test]
    fn a_full_round_grows_by_its_nets_sense_whichever_way_its_normal_faces() {
        use crate::surface::implicit::AnalyticSupport;
        let k = Kernel::default();
        let tilted = Axis2Placement::new(
            Point3::new(3.0, -2.0, 7.0),
            Vec3::new(0.6, 0.8, 0.0),
            Vec3::new(-0.48, 0.36, 0.8),
        );
        let mut checked = 0;
        for frame in [Axis2Placement::IDENTITY, tilted] {
            for swap in [false, true] {
                for inside in [false, true] {
                    let cone =
                        Cone::create_canonical(&k, &frame, 5.0, 5.0, 10.0, swap, inside).unwrap();
                    let at = cone.rev.position;
                    let sense = net_sense(cone.rev.base(), at.origin(), at.x_axis(), at.y_axis())
                        .unwrap()
                        .unwrap();
                    let surf = Surface::from(cone);
                    for change in [1.5, -1.5] {
                        let grown = surf
                            .create_offset_surface(&k, sense * change, 1e-9)
                            .unwrap()
                            .unwrap();
                        // a canonical cone of equal radii is not flagged a cylinder, so its
                        // support reads as a cone of semi-angle 0
                        let Some(AnalyticSupport::Cone {
                            base_radius: radius,
                            semi_angle_deg: 0.0,
                            ..
                        }) = AnalyticSupport::of(&grown)
                        else {
                            panic!("not a cylinder: swap {swap} inside {inside}");
                        };
                        assert!(
                            (radius - (5.0 + change)).abs() < 1e-12,
                            "{radius} for {change}: swap {swap} inside {inside}"
                        );
                        checked += 1;
                    }
                }
            }
        }
        assert_eq!(checked, 16);
    }

    /// An interval holding 0 proves no sign; one clear of it does.
    #[test]
    fn a_sign_within_its_rounding_is_not_proved() {
        let tiny = Ivl::from(1.0) - Ivl::from(1.0);
        assert_eq!(proved_sign(tiny), None);
        assert_eq!(proved_sign(Ivl::from(1.0) + Ivl::from(1e-300)), Some(1.0));
        assert_eq!(proved_sign(Ivl::from(-2.0) * Ivl::from(3.0)), Some(-1.0));
        assert_eq!(proved_sign(Ivl::new(f64::NAN, f64::NAN)), None);
        // a plane at 1e-170 radians to the neutral plane: |n x N|^2 underflows, its interval
        // holds 0, so no hinge is proved
        let d = Draft::new(
            Point3::ZERO,
            Vec3::new(1.0, 1e-170, 0.0),
            Vec3::new(1e-7, 0.0, 1.0),
            THETA,
        )
        .unwrap();
        assert_eq!(
            plane_draft(Point3::ZERO, Vec3::X, &d).unwrap_err(),
            DraftRefusal::PlaneParallelToNeutral
        );
    }

    /// A draft steeper than its hinge allows: the hinge x = 10, 0.99 y + 0.141 z = 0 is at
    /// sin alpha = 0.141 / |(0, 0.99, 0.141)| to the pull, so 10 degrees (sin 0.174) cannot be
    /// reached about it, refused naming alpha as the largest it can turn by, which it does;
    /// 5 degrees (sin 0.087) can.
    #[test]
    fn a_draft_steeper_than_its_hinge_is_refused() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let f = flat_face(&k, &b, 0, 10.0);
        let n = Vec3::new(0.0, 0.99, 0.141);
        let steep = Draft::new(Point3::ZERO, n, Vec3::Z, 2.0 * THETA).unwrap();
        let Err(DraftRefusal::AngleBeyondHinge { largest }) =
            draft_surface(&k, &b, f, &steep).unwrap()
        else {
            panic!("10 degrees is past the hinge")
        };
        let alpha = det::asin(0.141 / n.length());
        assert!(
            largest < alpha && alpha - largest < 1e-13,
            "{largest} {alpha}"
        );
        let widest = Draft::new(Point3::ZERO, n, Vec3::Z, largest).unwrap();
        assert!(draft_surface(&k, &b, f, &widest).unwrap().is_ok());
        let fine = Draft::new(Point3::ZERO, n, Vec3::Z, THETA).unwrap();
        let s = draft_surface(&k, &b, f, &fine).unwrap().unwrap();
        assert_eq!(s.procedural_blend().unwrap().recertify(&k).unwrap(), 0.0);
    }

    /// A face 1e-7 radians off parallel to a neutral plane that holds the pull to 1e-7: its
    /// hinge is proved to exist but not placed to the re-certification's rounding, a typed
    /// refusal (never an `InvalidInput` from the re-certification, nor a NaN hinge).
    #[test]
    fn an_ill_conditioned_hinge_is_refused() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let f = flat_face(&k, &b, 0, 10.0);
        let d = Draft::new(
            Point3::new(3.0, 0.0, 0.0),
            Vec3::new(1.0, 1e-7, 0.0),
            Vec3::new(1e-7, 0.0, 1.0),
            THETA,
        )
        .unwrap();
        assert_eq!(
            draft_surface(&k, &b, f, &d).unwrap().unwrap_err(),
            DraftRefusal::PlaneParallelToNeutral
        );
    }

    /// The pull against a cylinder's axis: a pin pulled down narrows going down, so drafted
    /// about its bottom it widens going up, radius 5 + z tan t.
    #[test]
    fn a_pin_pulled_against_its_axis() {
        let mut k = Kernel::default();
        let b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
        let f = curved_face(&k, &b);
        let down = Draft::new(Point3::ZERO, Vec3::Z, -Vec3::Z, THETA).unwrap();
        let s = draft_surface(&k, &b, f, &down).unwrap().unwrap();
        assert!(on(
            &k,
            &s,
            &Implicit::Cone {
                origin: Point3::ZERO,
                axis: Vec3::Z,
                radius: 5.0,
                tan_angle: det::tan(THETA)
            }
        ));
        assert_eq!(s.procedural_blend().unwrap().recertify(&k).unwrap(), 0.0);
    }

    /// A drafted face's definition moves rigidly or by a uniform scale with its net; a scale
    /// that is not uniform is refused (the kept-definition rule, as for exact rounds), the
    /// surface unchanged.
    #[test]
    fn a_drafted_face_refuses_a_scale_that_is_not_uniform() {
        let mut k = Kernel::default();
        let b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
        let f = curved_face(&k, &b);
        let mut s = draft_surface(&k, &b, f, &up()).unwrap().unwrap();
        let before = draft_to_record(&k, &s).unwrap();
        assert!(matches!(
            s.transform(
                &k,
                &Axis2Placement::IDENTITY,
                Some(Vec3::new(1.0, 2.0, 1.0))
            ),
            Err(SolidError::InvalidInput { .. })
        ));
        assert_eq!(draft_to_record(&k, &s).unwrap(), before);
        s.transform(
            &k,
            &Axis2Placement::IDENTITY,
            Some(Vec3::new(2.0, 2.0, 2.0)),
        )
        .unwrap();
        let mut turn = Axis2Placement::IDENTITY;
        turn.rotate_about_axis_at_point(0.7, Point3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 0.6, 0.8));
        s.transform(&k, &turn, None).unwrap();
        assert_eq!(s.procedural_blend().unwrap().recertify(&k).unwrap(), 0.0);
    }

    /// A drafted plane and a drafted cone through their record and back, the same numbers,
    /// re-certified.
    #[test]
    fn a_draft_goes_through_its_record_and_certifies_again() {
        let mut k = Kernel::default();
        let bx = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let cyl = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
        let frustum =
            crate::primitive::api_primitives::create_cone(&mut k, Point3::ZERO, 10.0, 8.0, 20.0)
                .unwrap();
        let fs = [
            (&bx, flat_face(&k, &bx, 0, 10.0)),
            (&cyl, curved_face(&k, &cyl)),
            (&frustum, curved_face(&k, &frustum)),
        ];
        for (b, f) in fs {
            let s = draft_surface(&k, b, f, &up()).unwrap().unwrap();
            let rec = draft_to_record(&k, &s).unwrap();
            let json = serde_json::to_string(&rec).unwrap();
            let back: crate::surface::procedural_blend::record::DraftRecord =
                serde_json::from_str(&json).unwrap();
            assert_eq!(back, rec);
            let rebuilt = draft_rebuild(&k, &back).unwrap();
            assert_eq!(draft_to_record(&k, &rebuilt).unwrap(), rec);
            // a net moved off its definition in the record is refused
            let mut off = rec.clone();
            off.angle = 2.0 * THETA;
            assert!(draft_rebuild(&k, &off).is_err());
        }
    }

    /// A 40 x 40 x 20 block with an r = 1 hole through it at (37, 20), 2 from the x = 40 side.
    /// Drafted 30 degrees inwards about its bottom, that side reaches x = 40 - z tan 30 degrees,
    /// so the hole's wall, which meets the side nowhere, lies inside the band the draft takes
    /// off and over the side itself: the draft would cut through it (#19686).
    #[test]
    fn a_draft_through_a_hole_near_the_side_is_reported() {
        use crate::boolean::api_brep::boolean_difference;
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::ZERO, 40.0, 40.0, 20.0).unwrap();
        let bore = create_cylinder(&mut k, Point3::new(37.0, 20.0, -1.0), 1.0, 22.0).unwrap();
        let mut b = boolean_difference(&mut k, block, bore).unwrap();
        let wall = curved_face(&k, &b);
        let f = flat_face(&k, &b, 0, 40.0);
        let steep = Draft::new(Point3::ZERO, Vec3::Z, Vec3::Z, THIRTY).unwrap();
        let s = draft_surface(&k, &b, f, &steep).unwrap().unwrap();
        let through = drafted_through(&k, &mut b, &[f], &[s]).unwrap().unwrap();
        assert_eq!((through.drafted, through.through), (f, wall));
        // the point is on the wall, behind the side's plane and past the drafted one:
        // 40 - z tan 30 degrees < x < 40
        let r = (det::powi(through.at.x - 37.0, 2) + det::powi(through.at.y - 20.0, 2)).sqrt();
        assert!((r - 1.0).abs() < 1e-9, "not on the wall: {:?}", through.at);
        let reached = 40.0 - through.at.z * det::tan(THIRTY);
        assert!(
            reached < through.at.x && through.at.x < 40.0,
            "{:?} {}",
            through.at,
            reached
        );
        assert!(through.depth > 0.0);
    }

    /// The same block with a pocket cut through the x = 40 side, opening y 15..25, z 5..15 and
    /// 5 deep, so that side is a rectangle with a rectangular hole in it and the pocket's floor
    /// is the face at x = 35. The drafted plane does reach past that floor (40 - 15 tan 30
    /// degrees is 31.3), but every point of the floor meets the side's plane inside the
    /// pocket's opening, over no part of the side: the drafted face passes through the empty
    /// pocket and cuts nothing. The box of the side's vertices, which knows only the side's
    /// outer edges, would name the floor.
    #[test]
    fn a_draft_into_the_empty_space_of_a_pocket_is_not_reported() {
        use crate::boolean::api_brep::boolean_difference;
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::ZERO, 40.0, 40.0, 20.0).unwrap();
        let pocket = create_box(&mut k, Point3::new(35.0, 15.0, 5.0), 6.0, 10.0, 10.0).unwrap();
        let mut b = boolean_difference(&mut k, block, pocket).unwrap();
        let f = flat_face(&k, &b, 0, 40.0);
        // the pocket is there, and its floor is a face of its own, meeting the side nowhere
        let floor = flat_face(&k, &b, 0, 35.0);
        assert_ne!(floor, f);
        let steep = Draft::new(Point3::ZERO, Vec3::Z, Vec3::Z, THIRTY).unwrap();
        let s = draft_surface(&k, &b, f, &steep).unwrap().unwrap();
        // the drafted plane is the one the case is read against, and it does reach past the floor
        assert!(on(
            &k,
            &s,
            &Implicit::Plane {
                origin: Point3::new(40.0, 0.0, 0.0),
                normal: Vec3::new(det::cos(THIRTY), 0.0, det::sin(THIRTY))
            }
        ));
        let reaches = 40.0 - 15.0 * det::tan(THIRTY);
        assert!(
            reaches < 35.0,
            "the drafted plane does not reach the floor: {reaches}"
        );
        assert_eq!(drafted_through(&k, &mut b, &[f], &[s]).unwrap(), None);
    }
}
