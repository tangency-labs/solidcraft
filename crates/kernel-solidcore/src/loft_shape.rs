//! Shape control of a loft (#16528): connectors, the points the walls join on every section, and
//! how the loft leaves its first section and arrives at its last. The app gives them on the
//! sections as it hands them to the loft, in the order it gives the sections; the loft may match
//! and build the sections last first ([`crate::build::loft_reversed`]), and this module turns
//! everything round for it in one place.
//!
//! No connector and both ends at their default build exactly the loft without them.
//!
//! An end's continuity (#20545) is how smoothly the loft meets the straight extrusion of that
//! section square to its plane (the side walls of a body extruded from it, whose face the
//! section may be): `g0` passes through the section as the loft always did, `g1` leaves square
//! to the plane, `g2` with no bend across the section, `g3` with no change of that bend
//! (solidcore's square ends, `solidcore_ops::sweep::LoftEnd::Square`).

use solidcore_ops::sweep::{LOFT_END_MOST_DRAFT, LoftEnd as OpsEnd, LoftLeave as OpsLeave, LoftPointRefusal, LoftSectionPoint, LoftShownConnector};

use crate::continuity_order::{Construction, Continuity};

use solidcore_record::{Plane, Seg2, Vec2, Vec3};

use crate::{KernelError, Result};

pub use solidcraft_kernel_api::op_values::{LoftEndFrame, LoftLeave, LoftPoint, LoftShape, LoftShown};

/// An end as solidcore takes it: the angle in radians. The one place degrees become radians.
fn leave_ops(leave: LoftLeave) -> OpsLeave {
    OpsLeave { angle: leave.angle.to_radians(), strength: leave.strength }
}

/// A loft's ends' continuity as solidcore takes it, in the order the loft is built (as
/// [`leaves`]): `g0` free, `g1` to `g3` square to the section's plane (or along its extrusion
/// drafted by the shape's `draft` and the end's angle together) with that many derivatives across
/// it, at the straight row's speed times the end's strength. Refused past `g3`, for a draft and
/// an angle past 85 degrees together, and beside an angle or a strength at the end that is at
/// `g0`, or connectors, which measure against the free loft.
pub(crate) fn ends(shape: &LoftShape, reversed: bool) -> Result<[OpsEnd; 2]> {
    let mut ends = [OpsEnd::Free; 2];
    for (i, (((end, g), draft), leave)) in ends.iter_mut().zip(shape.continuity).zip(shape.draft).zip(shape.leave).enumerate() {
        let g = crate::continuity_order::built_by(g, Construction::LoftEnds)?;
        if g != Continuity::G0 {
            let weight = leave.strength;
            let angle = draft + leave_ops(leave).angle;
            // (the largest angle in degrees can round past the kernel's largest in radians)
            if angle.abs() > LOFT_END_MOST_DRAFT + 1e-12 {
                let which = if i == 0 { "first" } else { "last" };
                return Err(KernelError::Invalid(format!(
                    "the angle at the loft's {which} section and the draft of the walls beside it come to more than 85 degrees: set a smaller angle"
                )));
            }
            let angle = angle.clamp(-LOFT_END_MOST_DRAFT, LOFT_END_MOST_DRAFT);
            *end = if angle == 0.0 {
                OpsEnd::Square { weight, order: g.order(), by_control_points: shape.control_point_ends }
            } else {
                OpsEnd::Drafted { angle, weight, order: g.order(), turned: leave.angle != 0.0 }
            };
        }
    }
    if !shape.free_ends() {
        if let Some(end) = shape.leave.iter().zip(shape.continuity).position(|(l, g)| g == Continuity::G0 && !l.is_default()) {
            let (which, other) = if end == 0 { ("first", "last") } else { ("last", "first") };
            return Err(KernelError::Invalid(format!(
                "the loft's {which} section is at g0 and its {other} above it: only the {other} takes an angle or strength then; set the {which} section back to angle 0 and strength 1, or its continuity above g0"
            )));
        }
        if !shape.connectors.is_empty() {
            return Err(KernelError::Invalid("not supported yet: loft connectors on a loft whose ends are above g0".into()));
        }
    }
    let [a, b] = ends;
    Ok(if reversed { [b, a] } else { [a, b] })
}

/// A loft's ends as solidcore takes them, in the order the loft is built: the last section given
/// first when the loft is built `reversed`. Each end's numbers are checked first, so a refusal
/// names the end as the app gave it.
pub(crate) fn leaves(shape: &LoftShape, reversed: bool) -> Result<[OpsLeave; 2]> {
    for (end, leave) in shape.leave.iter().enumerate() {
        if !leave.in_range() {
            let which = if end == 0 { "first" } else { "last" };
            return Err(KernelError::Invalid(format!(
                "the loft's {which} section takes an angle within 85 degrees either way and a strength above 0 and below 3"
            )));
        }
    }
    let [a, b] = shape.leave;
    Ok(if reversed { [leave_ops(b), leave_ops(a)] } else { [leave_ops(a), leave_ops(b)] })
}

/// A solid loft's [`leaves`] and [`ends`] together. With an end above `g0` the angle and the
/// strength are that end's own, so nothing is left for the leaves, which are then at their default.
pub(crate) fn solid_ends(shape: &LoftShape, reversed: bool) -> Result<([OpsLeave; 2], [OpsEnd; 2])> {
    let (leaves, ends) = (leaves(shape, reversed)?, ends(shape, reversed)?);
    Ok((if shape.free_ends() { leaves } else { [OpsLeave::default(); 2] }, ends))
}

/// The refusal of end angles and strengths, and of ends above `g0`, on a surface loft that
/// follows guide rails.
pub(crate) fn refuse_leave_with_rails(shape: &LoftShape, rails: usize) -> Result<()> {
    refuse_angle_with_rails(shape, rails)?;
    if rails > 0 && !shape.free_ends() {
        return Err(KernelError::Invalid("not supported yet: guide rails on a loft whose ends are above g0".into()));
    }
    Ok(())
}

/// The refusal of end angles and strengths on a loft that follows guide rails: the rails set how
/// the loft leaves its sections.
pub(crate) fn refuse_angle_with_rails(shape: &LoftShape, rails: usize) -> Result<()> {
    if rails > 0 && !shape.leaves_default() {
        return Err(KernelError::Invalid(
            "a loft that follows guide rails takes no end angle or strength: remove the rails, or set both ends back to angle 0 and strength 1"
                .into(),
        ));
    }
    Ok(())
}

/// solidcore's end frame as the kernel's.
pub(crate) fn end_frame(f: solidcore_ops::sweep::LoftEndFrame) -> LoftEndFrame {
    LoftEndFrame {
        foot: Vec3::from(f.foot),
        leaving: Vec3::from(f.leaving),
        speed: f.speed,
        tangent: Vec3::from(f.tangent),
        normal: f.normal.map(Vec3::from),
        outward: f.outward.map(Vec3::from),
    }
}

/// The frames of the ends of a loft built `reversed` (its last section given first), in the
/// order the sections are given.
pub(crate) fn frames_given(frames: [LoftEndFrame; 2], reversed: bool) -> [LoftEndFrame; 2] {
    let [a, b] = frames;
    if reversed { [b, a] } else { [a, b] }
}

/// What turns a loft's matching, on the sections as given, in the order given: connectors and
/// the points where guide rails meet the sections.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Pins<'a> {
    pub connectors: &'a [Vec<LoftPoint>],
    pub guides: &'a [Vec<LoftPoint>],
}

impl Pins<'_> {
    /// The connectors and the guides as solidcore's matching takes them, each point list in
    /// match order (turned round when the sections are matched `reversed`).
    pub(crate) fn ops(&self, reversed: bool) -> (Vec<Vec<LoftSectionPoint>>, Vec<Vec<LoftSectionPoint>>) {
        let each = |lists: &[Vec<LoftPoint>]| -> Vec<Vec<LoftSectionPoint>> {
            lists
                .iter()
                .map(|points| {
                    let mut out: Vec<LoftSectionPoint> = points.iter().map(|p| LoftSectionPoint { piece: p.piece, fraction: p.fraction }).collect();
                    if reversed {
                        out.reverse();
                    }
                    out
                })
                .collect()
        };
        (each(self.connectors), each(self.guides))
    }
}

/// The connectors the matching shows, their points turned back into the order the sections are
/// given.
pub(crate) fn shown(list: Vec<LoftShownConnector>, reversed: bool) -> Vec<LoftShown> {
    list.into_iter()
        .map(|c| {
            let mut points: Vec<LoftPoint> = c.points.iter().map(|p| LoftPoint { piece: p.piece, fraction: p.fraction }).collect();
            if reversed {
                points.reverse();
            }
            LoftShown { connector: c.connector, points }
        })
        .collect()
}

/// The matching's refusal as a sentence, sections numbered as the app gives them (`count` of
/// them, matched `reversed`), connectors and rails by their place in the lists, from 1.
pub(crate) fn refusal(r: &LoftPointRefusal, count: usize, reversed: bool) -> KernelError {
    let section = |s: usize| if reversed { count.saturating_sub(s) } else { s + 1 };
    let message = match *r {
        LoftPointRefusal::ConnectorOffSection { connector, section: s } => format!(
            "loft connector {} has no point on section {} (no such piece, or a fraction outside 0 to 1): move the connector or remove it",
            connector + 1,
            section(s)
        ),
        LoftPointRefusal::RailOffSection { rail, section: s } => {
            format!("guide rail {} does not meet section {} where the loft can pair it", rail + 1, section(s))
        }
        LoftPointRefusal::ConnectorsCoincide { first, second, section: s } => {
            format!("loft connectors {} and {} meet on section {} but not on every section: move one of them", first + 1, second + 1, section(s))
        }
        LoftPointRefusal::ConnectorsCross { first, second, section: s } => format!(
            "loft connectors {} and {} come round section {} in another order than round the first section, so the walls would cross: move one of them",
            first + 1,
            second + 1,
            section(s)
        ),
        LoftPointRefusal::ConnectorCrossesRail { connector, rail, section: s } => format!(
            "loft connector {} lies on the other side of guide rail {} on section {} than on the first section: move the connector",
            connector + 1,
            rail + 1,
            section(s)
        ),
        LoftPointRefusal::RailsCross { first, second, section: s } => {
            format!("guide rails {} and {} come round section {} in another order than round the first section", first + 1, second + 1, section(s))
        }
        LoftPointRefusal::WallsFold { section: s } => {
            let (a, b) = (section(s).min(section(s + 1)), section(s).max(section(s + 1)));
            format!(
                "the loft's walls would fold through themselves between sections {a} and {b}: the outlines run opposite ways at points the loft pairs. Add connectors between points that should meet, a section between them, or make the outlines more alike"
            )
        }
        LoftPointRefusal::ConnectorsTooLarge { first, second, most } => format!(
            "loft connectors are not taken on sections this large ({first} and {second} segments, more than {most} pairings): remove the connectors or draw the sections with fewer segments"
        ),
    };
    KernelError::Invalid(message)
}

/// The refusal of connectors where the loft re-splits its sections instead of matching them.
pub(crate) fn refuse_resplit() -> KernelError {
    KernelError::Invalid(
        "loft connectors are not taken on sections too large to match: remove the connectors or draw the sections with fewer segments".into(),
    )
}

/// The refusal of connectors on sections with holes.
pub(crate) fn refuse_holes() -> KernelError {
    KernelError::Invalid("loft connectors are not taken on sections with holes yet: remove the connectors or the holes".into())
}

/// The refusal of an end angle on sections with holes.
pub(crate) fn refuse_angle_holes() -> KernelError {
    KernelError::Invalid(
        "a loft through sections with holes takes no end angle yet: set both ends' angle back to 0 (a strength is taken), or remove the holes".into(),
    )
}

/// The refusal of connectors on a loft along three or more guide rails.
pub(crate) fn refuse_many_rails() -> KernelError {
    KernelError::Invalid("loft connectors are not taken on a loft along three or more guide rails: remove the connectors or rails".into())
}

/// solidcore's refusal of a loft's ends in the app's words: its reason names the ends in the
/// order the loft is built, turned back when that is `reversed`.
pub(crate) fn leave_refused(e: &solidcore_ops::Error, reversed: bool) -> Option<KernelError> {
    let solidcore_ops::Error::Refused { operation: "loft", reason } = e else { return None };
    let reason = if reversed {
        reason.replace("first section", "\u{1}").replace("last section", "first section").replace('\u{1}', "last section")
    } else {
        (*reason).to_string()
    };
    Some(KernelError::Invalid(format!("loft: {reason}")))
}

/// A strengthened solid's refusal, with the strength values and end names in the user's
/// section order. Stopped work keeps its own error so spacing fallbacks cannot swallow it.
pub(crate) fn ends_refused(e: solidcore_ops::Error, ends: [OpsEnd; 2], reversed: bool) -> KernelError {
    if crate::body::ops_stopped(&e) {
        return crate::body::ops_failure("loft", e);
    }
    if let Some(KernelError::Invalid(mut reason)) = leave_refused(&e, reversed) {
        for (i, end) in ends.into_iter().enumerate() {
            let weight = match end {
                OpsEnd::Free => continue,
                OpsEnd::Square { weight, .. } | OpsEnd::Drafted { weight, .. } => weight,
            };
            if weight != 1.0 {
                let which = if (i == 0) != reversed { "first" } else { "last" };
                reason.push_str(&format!(" ({which} section strength {weight})"));
            }
        }
        return KernelError::Invalid(reason);
    }
    crate::body::ops_failure("loft", e)
}

/// solidcore-ops' error in a loft section query, as the kernel's.
fn query_error(what: &str, e: solidcore_ops::Error) -> KernelError {
    match e {
        solidcore_ops::Error::Argument => {
            KernelError::Invalid(format!("{what}: a section or a point that is not finite, or a fraction not in 0 to 1"))
        }
        e => KernelError::Failed(format!("{what}: {e}")),
    }
}

/// The point of a loft section (`segs` on `plane`, as given) nearest `point`: its piece, the
/// fraction of that piece's own parameter, and how far it is (solidcore's
/// `solidcore_ops::sweep::loft_section_point`). `None` for a section with no pieces.
pub fn loft_section_point(plane: &Plane, segs: &[Seg2], point: Vec3) -> Result<Option<(LoftPoint, f64)>> {
    let section = solidcore_ops::sweep::LoftSection { plane: *plane, segs: segs.to_vec() };
    let found = solidcore_ops::sweep::loft_section_point(&section, point.into()).map_err(|e| query_error("loft section point", e))?;
    Ok(found.map(|(p, d)| (LoftPoint { piece: p.piece, fraction: p.fraction }, d)))
}

/// The length along a loft section's outline polyline `points` at each of its points, from 0 at
/// the first, and whether it closes (solidcore's `solidcore_ops::sweep::loft_outline_lengths`).
pub fn loft_outline_lengths(points: &[Vec3]) -> (Vec<f64>, bool) {
    let given: Vec<[f64; 3]> = points.iter().map(|p| <[f64; 3]>::from(*p)).collect();
    solidcore_ops::sweep::loft_outline_lengths(&given)
}

/// The place along a loft section's outline polyline `points` (its length from the first point;
/// `lengths` as [`loft_outline_lengths`] gives them) of its point nearest `point` (solidcore's
/// `solidcore_ops::sweep::loft_outline_place`).
pub fn loft_outline_place(points: &[Vec3], lengths: &[f64], point: Vec3) -> f64 {
    let given: Vec<[f64; 3]> = points.iter().map(|p| <[f64; 3]>::from(*p)).collect();
    solidcore_ops::sweep::loft_outline_place(&given, lengths, point.into())
}

pub use solidcraft_kernel_api::op_values::LoftArrowsGiven;

/// The directions a loft end's arrows stand in: the unit direction of the strength arrow at
/// angle 0, and the unit direction square to it a positive angle turns it towards (`None` where
/// none is found). `None` where no direction is found (solidcore's
/// `solidcore_ops::sweep::loft_end_arrows`).
pub fn loft_end_arrows(given: &LoftArrowsGiven) -> Option<(Vec3, Option<Vec3>)> {
    let arr = |v: Vec3| <[f64; 3]>::from(v);
    let ops = solidcore_ops::sweep::LoftEndArrowsGiven {
        foot: arr(given.foot),
        other: given.other.map(arr),
        leaving: given.leaving.map(arr),
        normal: given.normal.map(arr),
        tangent: given.tangent.map(arr),
        outward: given.outward.map(arr),
        draft: given.draft,
        outline: given.outline.iter().map(|p| arr(*p)).collect(),
        lengths: given.lengths.to_vec(),
    };
    let arrows = solidcore_ops::sweep::loft_end_arrows(&ops)?;
    Some((Vec3::from(arrows.direction), arrows.side.map(Vec3::from)))
}

/// The angle (degrees) the pointer's ray (from `origin` along the unit `ray`) turns a loft end's
/// angle arrow to, in the plane through `foot` of the arrows' `direction` and `side`
/// ([`loft_end_arrows`]): 0 along `side`, negative towards `direction`. `None` where the ray runs
/// nearly in that plane (solidcore's `solidcore_ops::sweep::loft_arrow_angle`).
pub fn loft_arrow_angle(origin: Vec3, ray: Vec3, foot: Vec3, direction: Vec3, side: Vec3) -> Option<f64> {
    solidcore_ops::sweep::loft_arrow_angle(origin.into(), ray.into(), foot.into(), direction.into(), side.into())
}

/// The point at `fraction` (0 to 1) of a curve given as `pieces` of equal share (solidcore's
/// `solidcore_ops::sweep::profile_curve_point`).
pub fn profile_curve_point(pieces: &[Seg2], fraction: f64) -> Result<Vec2> {
    solidcore_ops::sweep::profile_curve_point(pieces, fraction).map_err(|e| query_error("curve point", e))
}

/// The fraction (0 to 1) of a curve given as `pieces` of equal share nearest `point`, and how far
/// it is, searching piece `hint` alone where it is given (solidcore's
/// `solidcore_ops::sweep::profile_curve_fraction`). `None` for no pieces.
pub fn profile_curve_fraction(pieces: &[Seg2], point: Vec2, hint: Option<usize>) -> Result<Option<(f64, f64)>> {
    solidcore_ops::sweep::profile_curve_fraction(pieces, point, hint).map_err(|e| query_error("curve fraction", e))
}

/// Whether closed sections all in one plane bound the flat sheet between them (#33031) in a surface
/// loft along `rails` with `shape`: nothing draws it off the plane.
pub(crate) fn makes_ring(rails: &[Vec<Vec3>], shape: &LoftShape) -> bool {
    rails.is_empty() && shape.leaves_default() && shape.free_ends()
}

/// The points the skin of the loft through `sections` (plane and segments, in the order given;
/// `joins[s]` its segments' joins, `rails` its guide rails, `shape` its connectors) pairs with
/// `point` on section `section`: one on every section, in the order given (solidcore's
/// `solidcore_ops::sweep::loft_paired_points`, asked in the order the loft is matched in). `None`
/// where the skin's pairing cannot be read there. `ring` as [`crate::loft_shown`] takes it.
pub fn loft_paired_points(
    sections: &[(Plane, Vec<Seg2>)],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    shape: &LoftShape,
    ring: bool,
    section: usize,
    point: LoftPoint,
) -> Result<Option<Vec<LoftPoint>>> {
    let closed = sections.iter().all(|(_, chain)| crate::surfaces::loft_section_closed(chain));
    let mut loops: Vec<(Plane, solidcore_record::Loop2)> = sections.iter().map(|(p, c)| (*p, solidcore_record::Loop2 { segs: c.clone() })).collect();
    let reversed = closed && crate::build::closed_loft_reversed(&mut loops, ring && makes_ring(rails, shape))?;
    let guides = if closed { crate::build::rail_guides(&loops, rails) } else { Vec::new() };
    let (connectors, guides) = Pins { connectors: &shape.connectors, guides: &guides }.ops(reversed);
    let mut given: Vec<solidcore_ops::sweep::LoftSection> =
        loops.into_iter().map(|(plane, l)| solidcore_ops::sweep::LoftSection { plane, segs: l.segs }).collect();
    let mut flags: Vec<Vec<bool>> = sections
        .iter()
        .enumerate()
        .map(|(k, (_, chain))| (0..chain.len()).map(|i| (closed || i > 0) && joins.get(k).and_then(|j| j.get(i)).copied().unwrap_or(false)).collect())
        .collect();
    let mut k = section;
    if reversed {
        given.reverse();
        flags.reverse();
        k = sections.len().saturating_sub(1).saturating_sub(section);
    }
    let asked = LoftSectionPoint { piece: point.piece, fraction: point.fraction };
    let by_rounding = !shape.steady_halves;
    let paired = solidcore_ops::sweep::loft_paired_points(&given, &flags, &connectors, &guides, k, asked, crate::build::MAX_SEGS, by_rounding)
        .map_err(|e| query_error("loft pairing", e))?;
    Ok(paired.map(|mut points| {
        if reversed {
            points.reverse();
        }
        points.into_iter().map(|p| LoftPoint { piece: p.piece, fraction: p.fraction }).collect()
    }))
}
