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

use solidcore_ops::sweep::{LoftEnd as OpsEnd, LoftLeave as OpsLeave, LoftPointRefusal, LoftSectionPoint, LoftShownConnector};

use crate::continuity_order::{Construction, Continuity};

use solidcore_record::{Plane, Seg2, Vec2, Vec3};

use crate::{KernelError, Result};

/// A point on a loft section as the app gives it: the section's piece (its segment index, as
/// the section is given) and the fraction of that piece's own parameter, 0 at its start and 1 at
/// its end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoftPoint {
    pub piece: usize,
    pub fraction: f64,
}

/// How a loft leaves its first section or arrives at its last, against the loft without it:
/// the direction it leaves in turned by `angle` (degrees, within 85 either way; positive from
/// the section plane's normal towards the section's outward normal) and its strength scaled by
/// `strength` (above 0, below 3). The default, angle 0 and strength 1, is the loft as without it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoftLeave {
    pub angle: f64,
    pub strength: f64,
}

impl Default for LoftLeave {
    fn default() -> Self {
        Self { angle: 0.0, strength: 1.0 }
    }
}

impl LoftLeave {
    /// The most an end's angle turns, either way (degrees).
    pub const MOST_ANGLE: f64 = 85.0;
    /// An end's strength is below this (and above 0).
    pub const STRENGTH_BELOW: f64 = 3.0;

    /// Whether it leaves as the loft without it does: angle 0 and strength 1.
    pub fn is_default(&self) -> bool {
        self.angle == 0.0 && self.strength == 1.0
    }

    /// Whether its numbers are in range: a finite angle within [`Self::MOST_ANGLE`] either way,
    /// a strength above 0 and below [`Self::STRENGTH_BELOW`].
    pub fn in_range(&self) -> bool {
        self.angle.is_finite()
            && self.angle.abs() <= Self::MOST_ANGLE
            && self.strength.is_finite()
            && self.strength > 0.0
            && self.strength < Self::STRENGTH_BELOW
    }

    /// As solidcore takes it: the angle in radians. The one place degrees become radians.
    fn ops(self) -> OpsLeave {
        OpsLeave { angle: self.angle.to_radians(), strength: self.strength }
    }
}

/// A loft's shape control: its connectors, each one point on every section in the order the
/// sections are given, how it leaves its first and arrives at its last section given, and how
/// smoothly it meets each end section's extrusion (`continuity`, `g0` at both ends: as without
/// it).
#[derive(Clone, Debug, PartialEq)]
pub struct LoftShape {
    pub connectors: Vec<Vec<LoftPoint>>,
    pub leave: [LoftLeave; 2],
    pub continuity: [Continuity; 2],
    /// The draft (radians) each end above `g0` leaves along: 0 square to the section's plane,
    /// otherwise along the section's extrusion drafted by it, outward from its inside when
    /// positive (a body's drafted walls, where the section is its face).
    pub draft: [f64; 2],
}

impl Default for LoftShape {
    fn default() -> Self {
        Self { connectors: Vec::new(), leave: [LoftLeave::default(); 2], continuity: [Continuity::G0; 2], draft: [0.0; 2] }
    }
}

impl LoftShape {
    /// Whether it changes nothing: no connector, both ends at their default and at `g0`.
    pub fn is_plain(&self) -> bool {
        self.connectors.is_empty() && self.leaves_default() && self.free_ends()
    }

    /// Whether both ends only pass through their sections (`g0`).
    pub fn free_ends(&self) -> bool {
        self.continuity == [Continuity::G0; 2]
    }

    /// The ends' continuity as solidcore takes it, in the order the loft is built (as
    /// [`Self::leaves`]): `g0` free, `g1` to `g3` square to the section's plane (or along its
    /// extrusion drafted by [`Self::draft`]) with that many derivatives across it, at the
    /// straight row's speed. Refused past `g3`, and beside an end
    /// angle or strength or connectors, which measure against the free loft.
    pub(crate) fn ends(&self, reversed: bool) -> Result<[OpsEnd; 2]> {
        let mut ends = [OpsEnd::Free; 2];
        for ((end, g), angle) in ends.iter_mut().zip(self.continuity).zip(self.draft) {
            let g = crate::continuity_order::built_by(g, Construction::LoftEnds)?;
            if g != Continuity::G0 {
                *end = if angle == 0.0 {
                    OpsEnd::Square { weight: 1.0, order: g.order() }
                } else {
                    OpsEnd::Drafted { angle, weight: 1.0, order: g.order() }
                };
            }
        }
        if !self.free_ends() {
            if !self.leaves_default() {
                return Err(KernelError::Invalid(
                    "an end angle or strength needs both ends of the loft at g0: set the continuity to g0, or set both ends back to angle 0 and strength 1"
                        .into(),
                ));
            }
            if !self.connectors.is_empty() {
                return Err(KernelError::Invalid("not supported yet: loft connectors on a loft whose ends are above g0".into()));
            }
        }
        let [a, b] = ends;
        Ok(if reversed { [b, a] } else { [a, b] })
    }

    /// Whether both ends leave as the loft without them does.
    pub fn leaves_default(&self) -> bool {
        self.leave.iter().all(LoftLeave::is_default)
    }

    /// The ends as solidcore takes them, in the order the loft is built: the last section given
    /// first when the loft is built `reversed`. Each end's numbers are checked first, so a
    /// refusal names the end as the app gave it.
    pub(crate) fn leaves(&self, reversed: bool) -> Result<[OpsLeave; 2]> {
        for (end, leave) in self.leave.iter().enumerate() {
            if !leave.in_range() {
                let which = if end == 0 { "first" } else { "last" };
                return Err(KernelError::Invalid(format!(
                    "the loft's {which} section takes an angle within 85 degrees either way and a strength above 0 and below 3"
                )));
            }
        }
        let [a, b] = self.leave;
        Ok(if reversed { [b.ops(), a.ops()] } else { [a.ops(), b.ops()] })
    }

    /// The refusal of end angles and strengths, and of ends above `g0`, on a loft that follows
    /// guide rails.
    pub(crate) fn refuse_leave_with_rails(&self, rails: usize) -> Result<()> {
        if rails > 0 && !self.leaves_default() {
            return Err(KernelError::Invalid(
                "a loft that follows guide rails takes no end angle or strength: remove the rails, or set both ends back to angle 0 and strength 1"
                    .into(),
            ));
        }
        if rails > 0 && !self.free_ends() {
            return Err(KernelError::Invalid("not supported yet: guide rails on a loft whose ends are above g0".into()));
        }
        Ok(())
    }
}

/// What a loft with no end condition does at a point of its first or last section (#16528): what
/// an end's angle and strength act on there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoftEndFrame {
    /// The point, on the loft.
    pub foot: Vec3,
    /// The unit direction the loft leaves the section in, into the loft.
    pub leaving: Vec3,
    /// The length of the loft's derivative across the sections there, the parameter across them
    /// running from 0 to 1.
    pub speed: f64,
    /// The section's unit tangent there.
    pub tangent: Vec3,
    /// The section plane's unit normal towards the loft; `None` where the section does not lie
    /// in a plane.
    pub normal: Option<Vec3>,
    /// The section's unit outward normal in its plane there (the side a positive angle turns
    /// to); `None` with `normal`.
    pub outward: Option<Vec3>,
}

impl LoftEndFrame {
    /// solidcore's frame as the kernel's.
    pub(crate) fn of(f: solidcore_ops::sweep::LoftEndFrame) -> Self {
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
    pub(crate) fn given(frames: [LoftEndFrame; 2], reversed: bool) -> [LoftEndFrame; 2] {
        let [a, b] = frames;
        if reversed { [b, a] } else { [a, b] }
    }
}

/// A connector the loft shows: one given (its place in the list), or a pair of vertices the
/// matching found by itself (`None`), with its point on every section in the order given.
#[derive(Clone, Debug, PartialEq)]
pub struct LoftShown {
    pub connector: Option<usize>,
    pub points: Vec<LoftPoint>,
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

/// What a loft end's arrows are drawn from: their foot, the other end's foot, the kernel's frame
/// there ([`LoftEndFrame`]; each part `None` where it gives none), and the section's outline with
/// its [`loft_outline_lengths`].
#[derive(Clone, Copy, Debug)]
pub struct LoftArrowsGiven<'a> {
    pub foot: Vec3,
    pub other: Option<Vec3>,
    pub leaving: Option<Vec3>,
    pub normal: Option<Vec3>,
    pub tangent: Option<Vec3>,
    pub outward: Option<Vec3>,
    pub outline: &'a [Vec3],
    pub lengths: &'a [f64],
}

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

/// The points the skin of the loft through `sections` (plane and segments, in the order given;
/// `joins[s]` its segments' joins, `rails` its guide rails, `shape` its connectors) pairs with
/// `point` on section `section`: one on every section, in the order given (solidcore's
/// `solidcore_ops::sweep::loft_paired_points`, asked in the order the loft is matched in). `None`
/// where the skin's pairing cannot be read there.
pub fn loft_paired_points(
    sections: &[(Plane, Vec<Seg2>)],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    shape: &LoftShape,
    section: usize,
    point: LoftPoint,
) -> Result<Option<Vec<LoftPoint>>> {
    let closed = sections.iter().all(|(_, chain)| crate::surfaces::loft_section_closed(chain));
    let loops: Vec<(Plane, solidcore_record::Loop2)> = sections.iter().map(|(p, c)| (*p, solidcore_record::Loop2 { segs: c.clone() })).collect();
    let reversed = closed && crate::build::loft_reversed(&loops)?;
    let guides = if closed { crate::build::rail_guides(&loops, rails) } else { Vec::new() };
    let (connectors, guides) = Pins { connectors: &shape.connectors, guides: &guides }.ops(reversed);
    let mut given: Vec<solidcore_ops::sweep::LoftSection> =
        sections.iter().map(|(plane, chain)| solidcore_ops::sweep::LoftSection { plane: *plane, segs: chain.clone() }).collect();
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
    let paired = solidcore_ops::sweep::loft_paired_points(&given, &flags, &connectors, &guides, k, asked, crate::build::MAX_SEGS)
        .map_err(|e| query_error("loft pairing", e))?;
    Ok(paired.map(|mut points| {
        if reversed {
            points.reverse();
        }
        points.into_iter().map(|p| LoftPoint { piece: p.piece, fraction: p.fraction }).collect()
    }))
}
