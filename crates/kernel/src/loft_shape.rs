//! Shape control of a loft (#16528): connectors, the points the walls join on every section, and
//! how the loft leaves its first section and arrives at its last. The app gives them on the
//! sections as it hands them to the loft, in the order it gives the sections, and scx's loft
//! takes them in that order (`scx_make::loft::Loft::with_connectors`, `LoftEnd::Leave`).
//!
//! No connector and both ends at their default build exactly the loft without them.

use scx_make::loft::{Connector, Leave as OpsLeave, LeaveRule, Leaves, LoftRefusal, SectionPoint as LoftSectionPoint};
use scx_num::frame::Frame;
use scx_num::vector2d::Point2;
use scx_num::vector3d::{Point3, Vec3 as XVec3};
use solidcraft_math::det::DetMath as _;

use solidcraft_geom::prelude::*;
use solidcraft_values::{Plane, Seg2, Vec2, Vec3};

use crate::{KernelError, Result};

/// A point as scx's.
pub(crate) fn xp(v: Vec3) -> Point3 {
    Point3::new(v.x, v.y, v.z)
}

/// A vector as scx's.
pub(crate) fn xv(v: Vec3) -> XVec3 {
    XVec3::new(v.x, v.y, v.z)
}

/// An scx point as SolidCraft's.
pub(crate) fn sp(p: Point3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

/// An scx vector as SolidCraft's.
pub(crate) fn sv(v: XVec3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

/// `plane` as an scx frame: its origin, its normal as z and its x, so a sketch point's
/// coordinates are the frame's.
pub(crate) fn frame_of(plane: &Plane) -> Result<Frame> {
    Frame::new(xp(plane.origin), xv(plane.x.cross(plane.y)), xv(plane.x))
        .ok_or_else(|| KernelError::Invalid("a section's plane is not finite and orthonormal".into()))
}

/// A sketch segment as scx's, in its plane's frame ([`frame_of`]).
pub(crate) fn segment_of(s: &Seg2) -> Result<scx_planar::Segment> {
    use scx_num::frame::Sense;
    let p = |q: Vec2| Point2::new(q.x, q.y);
    let sense = |ccw: bool| if ccw { Sense::Forward } else { Sense::Reversed };
    Ok(match *s {
        Seg2::Line { a, b } => scx_planar::Segment::line(p(a), p(b)),
        Seg2::Arc { center, radius, start, sweep } => {
            if !(radius.is_finite() && radius > 0.0 && sweep.is_finite() && start.is_finite() && sweep != 0.0)
                || sweep.abs() > std::f64::consts::TAU + 1e-9
            {
                return Err(KernelError::Invalid(format!("an arc of radius {radius} sweeping {sweep}")));
            }
            let at = |a: f64| Point2::new(center.x + radius * a.det_cos(), center.y + radius * a.det_sin());
            if (sweep.abs() - std::f64::consts::TAU).abs() <= 1e-9 {
                let seam = (at(start) - p(center)).normalized().ok_or_else(|| KernelError::Invalid("a circle with no seam direction".into()))?;
                scx_planar::Segment::circle_from(p(center), radius, seam, sense(sweep > 0.0))
            } else {
                scx_planar::Segment::arc(p(center), at(start), at(start + sweep), sense(sweep > 0.0))
            }
        }
        Seg2::Cubic { p0, p1, p2, p3 } => scx_planar::Segment::cubic(p(p0), p(p1), p(p2), p(p3)),
        Seg2::Conic { a, apex, b, w } => {
            scx_planar::Segment::conic(p(a), p(apex), p(b), w).ok_or_else(|| KernelError::Invalid(format!("a conic of weight {w}")))?
        }
        Seg2::Bezier { n, p: ctrl } => crate::scx::ops::bezier(n, &ctrl, p).map_err(KernelError::from)?,
    })
}

/// A section (`segs` on `plane`) as scx's loft section.
pub(crate) fn section_of(plane: &Plane, segs: &[Seg2]) -> Result<scx_make::loft::Section> {
    Ok(scx_make::loft::Section::new(frame_of(plane)?, segs.iter().map(segment_of).collect::<Result<_>>()?))
}

/// scx's refusal of a construction as the kernel's error: input it refuses is invalid input,
/// anything else a failure.
pub(crate) fn make_error(what: &str, e: scx_make::MakeError) -> KernelError {
    match e {
        scx_make::MakeError::Refused(_) | scx_make::MakeError::Loft(scx_make::loft::LoftError::Refused(_)) => {
            KernelError::Invalid(format!("{what}: {e}"))
        }
        e => KernelError::Failed(format!("{what}: {e}")),
    }
}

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

    /// As scx takes it: the angle in radians. The one place degrees become radians.
    pub(crate) fn ops(self) -> OpsLeave {
        OpsLeave { angle: self.angle.to_radians(), strength: self.strength }
    }
}

/// Where along an end a loft holds the angle of its [`LoftLeave`] (behaviour decision 159, scx
/// PF8131). It says nothing where both ends' angles are 0: the loft is then the same under either.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoftAngleRule {
    /// At every point of the end. An end with a piece that is neither a line nor a circular arc is
    /// held as [`Self::ControlPoints`] holds it, and the feature says how far off it is
    /// ([`crate::FeatureNote::LoftAngleOff`]).
    #[default]
    AlongEnd,
    /// At the section's control points only, the walls drifting off the angle between them without
    /// a word: lofts saved before that rule, which keep the shape they were made with.
    ControlPoints,
}

impl LoftAngleRule {
    /// As scx takes it.
    pub(crate) fn ops(self) -> LeaveRule {
        match self {
            Self::AlongEnd => LeaveRule::AlongEnd,
            Self::ControlPoints => LeaveRule::ControlPoints,
        }
    }
}

/// An scx loft whose end angles are held by `rule`, free at both ends. Every loft of this crate
/// starts here: scx's own `new` holds them along the end without asking, so a call that forgot a
/// saved loft's rule would change its shape in silence (the test `every_loft_names_its_angle_rule`).
pub(crate) fn loft_by(rule: LoftAngleRule) -> scx_make::loft::Loft {
    scx_make::loft::Loft::new().with_leave_rule(rule.ops())
}

/// A surface loft through curve sections (`scx_make::loft::loft_sheet`) whose end angles are held
/// by `rule`: the one call of it, as [`loft_by`] is for the others.
pub(crate) fn sheet_by(
    sections: &[Vec<scx_make::PatchSide>],
    degree: usize,
    leaves: [OpsLeave; 2],
    rule: LoftAngleRule,
    cx: &mut scx_brep::op::Cx<'_>,
) -> std::result::Result<scx_make::Made<scx_make::loft::LoftSheet>, scx_make::MakeError> {
    scx_make::loft::loft_sheet(sections, degree, Leaves::from(leaves).with_rule(rule.ops()), cx)
}

/// A loft's shape control: its connectors, each one point on every section in the order the
/// sections are given, how it leaves its first and arrives at its last section given, and how
/// smoothly it meets each end section's extrusion (`continuity`, `g0` at both ends: as without
/// it).
#[derive(Clone, Debug, PartialEq)]
pub struct LoftShape {
    pub connectors: Vec<Vec<LoftPoint>>,
    pub leave: [LoftLeave; 2],
    /// Where along each end the angle of its `leave` is held.
    pub angle_rule: LoftAngleRule,
    pub continuity: [crate::Continuity; 2],
    /// The draft (radians) each end above `g0` leaves along: 0 square to the section's plane,
    /// otherwise along the section's extrusion drafted by it, outward from its inside when
    /// positive (a body's drafted walls, where the section is its face).
    pub draft: [f64; 2],
    /// The sections are spaced as before #33625, by the distances between their homogeneous
    /// control points, so a loft through arcs, ellipses or conics keeps the shape it was made with
    /// then. Off, they are spaced by points on them, and where the loft lies does not change it.
    /// scx has only the second spacing (`scx_nurbs_surface::skin`), so an older loft built again
    /// on it takes that one ([`Self::is_plain`] still tells them apart); its saved body is kept
    /// until the feature is edited (behaviour decision 115).
    pub homogeneous_spacing: bool,
    /// An end above `g0` between two circles leaves by the distances between their arcs' control
    /// points, as before #38055, so a loft made then keeps the shape it had, creased at the arcs'
    /// ends. Off, it leaves by the distances between the circles' points. scx takes one distance
    /// for the whole section (`scx_make::loft`, "Ends"), which leaves no crease, so an older loft
    /// built again on it takes that one; its saved body is kept until the feature is edited, as
    /// for [`Self::homogeneous_spacing`].
    pub control_point_ends: bool,
    /// Where an open section has fewer curves than another, its longest is cut in half, and of two
    /// equally long ones always the last. Off, the rounding of their lengths says which, as before
    /// #38790. scx has one cut, the older one, until its PF9965, so a loft comes out the same
    /// either way.
    pub steady_halves: bool,
}

impl Default for LoftShape {
    fn default() -> Self {
        Self {
            connectors: Vec::new(),
            leave: [LoftLeave::default(); 2],
            angle_rule: LoftAngleRule::default(),
            continuity: [crate::Continuity::G0; 2],
            draft: [0.0; 2],
            homogeneous_spacing: false,
            control_point_ends: false,
            steady_halves: false,
        }
    }
}

impl LoftShape {
    /// Whether it changes nothing: no connector, both ends at their default and at `g0`, the
    /// sections spaced as a new loft's. [`Self::angle_rule`] is not asked: with both ends at their
    /// default it changes nothing.
    pub fn is_plain(&self) -> bool {
        self.connectors.is_empty() && self.leaves_default() && self.free_ends() && !self.homogeneous_spacing
    }

    /// Whether both ends only pass through their sections (`g0`).
    pub fn free_ends(&self) -> bool {
        self.continuity == [crate::Continuity::G0; 2]
    }

    /// The ends above `g0` as scx takes them, in the order the loft is built (as
    /// [`Self::leaves`]): `g1` to `g3` square to the section's plane
    /// (`scx_make::loft::LoftEnd::Square`), or along its extrusion drafted by [`Self::draft`]
    /// (`LoftEnd::Drafted`), with that many derivatives across it, at the straight row's speed.
    /// `None` with both ends free. Refused past `g3`, and beside an end angle or strength or
    /// connectors, which measure against the free loft.
    pub(crate) fn ends(&self, reversed: bool) -> Result<Option<[scx_make::loft::LoftEnd; 2]>> {
        use scx_make::loft::LoftEnd;
        if self.free_ends() {
            return Ok(None);
        }
        if !self.leaves_default() {
            return Err(KernelError::Invalid(
                "an end angle or strength needs both ends of the loft at g0: set the continuity to g0, or set both ends back to angle 0 and strength 1"
                    .into(),
            ));
        }
        if !self.connectors.is_empty() {
            return Err(KernelError::Invalid("not supported yet: loft connectors on a loft whose ends are above g0".into()));
        }
        let mut ends = [LoftEnd::Free; 2];
        for ((end, g), angle) in ends.iter_mut().zip(self.continuity).zip(self.draft) {
            let g = crate::continuity_order::built_by(g, crate::Construction::LoftEnds)?;
            if !angle.is_finite() {
                return Err(KernelError::Invalid("a loft end's draft is not finite".into()));
            }
            if g != crate::Continuity::G0 {
                *end = if angle == 0.0 {
                    LoftEnd::Square { weight: 1.0, order: g.order() }
                } else {
                    LoftEnd::Drafted { angle, weight: 1.0, order: g.order() }
                };
            }
        }
        let [a, b] = ends;
        Ok(Some(if reversed { [b, a] } else { [a, b] }))
    }

    /// Whether both ends leave as the loft without them does.
    pub fn leaves_default(&self) -> bool {
        self.leave.iter().all(LoftLeave::is_default)
    }

    /// The ends as scx takes them, in the order the loft is built: the last section given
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

    /// The refusal of end angles and strengths on a loft that follows guide rails: the rails set
    /// how the loft leaves its sections.
    pub(crate) fn refuse_angle_with_rails(&self, rails: usize) -> Result<()> {
        if rails > 0 && !self.leaves_default() {
            return Err(KernelError::Invalid(
                "a loft that follows guide rails takes no end angle or strength: remove the rails, or set both ends back to angle 0 and strength 1"
                    .into(),
            ));
        }
        Ok(())
    }

    /// The refusal of end angles and strengths, and of ends above `g0`, on a surface loft that
    /// follows guide rails.
    pub(crate) fn refuse_leave_with_rails(&self, rails: usize) -> Result<()> {
        self.refuse_angle_with_rails(rails)?;
        if rails > 0 && !self.free_ends() {
            return Err(KernelError::Invalid("not supported yet: guide rails on a loft whose ends are above g0".into()));
        }
        Ok(())
    }

    /// The refusal of ends above `g0` on a solid loft along three or more guide rails; along one
    /// or two the ends are taken (#7830).
    pub(crate) fn refuse_ends_with_many_rails(&self, rails: usize) -> Result<()> {
        if rails > 2 && !self.free_ends() {
            return Err(KernelError::Invalid("not supported yet: three or more guide rails on a loft whose ends are above g0".into()));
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
    /// scx's frame as the kernel's.
    pub(crate) fn of(f: scx_make::loft::EndFrame) -> Self {
        LoftEndFrame {
            foot: sp(f.foot),
            leaving: sv(*f.leaving),
            speed: f.speed,
            tangent: sv(*f.tangent),
            normal: f.normal.map(|n| sv(*n)),
            outward: f.outward.map(|n| sv(*n)),
        }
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
    /// The connectors and the guides as scx's matching takes them, each point list in
    /// match order (turned round when the sections are matched `reversed`).
    pub(crate) fn ops(&self, reversed: bool) -> (Vec<Vec<LoftSectionPoint>>, Vec<Vec<LoftSectionPoint>>) {
        let each = |lists: &[Vec<LoftPoint>]| -> Vec<Vec<LoftSectionPoint>> {
            lists
                .iter()
                .map(|points| {
                    let mut out: Vec<LoftSectionPoint> = points.iter().map(|p| LoftSectionPoint { segment: p.piece, fraction: p.fraction }).collect();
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
pub(crate) fn shown(list: Vec<Connector>, reversed: bool) -> Vec<LoftShown> {
    list.into_iter()
        .map(|c| {
            let mut points: Vec<LoftPoint> = c.points.iter().map(|p| LoftPoint { piece: p.segment, fraction: p.fraction }).collect();
            if reversed {
                points.reverse();
            }
            LoftShown { connector: c.given, points }
        })
        .collect()
}

/// Where a guide rail runs, for one that misses a section's curves.
pub(crate) const RAIL_OUTSIDE: &str = "a guide rail runs along the outside of the loft, through a point of every section's outline (a single curve through the middle of every section is a centerline instead)";

/// How far `p`, seen square to `plane`, is from the curves `segs` drawn on it.
pub(crate) fn off_section(plane: &Plane, segs: &[Seg2], p: Vec3) -> f64 {
    /// How near the section's curves are followed (mm): a refusal shows thousandths.
    const CHORD: f64 = 1e-5;
    let hit = plane.to_local(p);
    let mut least = f64::INFINITY;
    for line in segs.iter().map(|s| s.polyline(CHORD)) {
        for piece in line.windows(2) {
            let [p, q] = piece else { continue };
            let along = *q - *p;
            let square = along.dot(along);
            let t = if square > 0.0 { ((hit - *p).dot(along) / square).clamp(0.0, 1.0) } else { 0.0 };
            least = least.min(hit.dist(*p + along * t));
        }
    }
    least
}

/// scx's refusal `e` of a rail that crosses a section's plane away from its curves, with how far
/// away (#36713): the least distance from a crossing of the rail with the plane to the section's
/// curves. `None` for any other refusal, or a rail that nowhere meets the plane. `point_first`: the
/// sections run last picked first, after a point picked before them all, and are numbered as picked.
pub(crate) fn rail_off_section(
    e: &scx_make::MakeError,
    sections: &[(&Plane, &[Seg2])],
    rails: &[Vec<Vec3>],
    point_first: bool,
) -> Option<KernelError> {
    let scx_make::MakeError::Loft(scx_make::loft::LoftError::Refused(LoftRefusal::OffSection { rail, section })) = e else { return None };
    let (plane, segs) = sections.get(*section)?;
    let points = rails.get(*rail)?;
    let normal = plane.normal();
    let height = |p: Vec3| (p - plane.origin).dot(normal);
    let mut least = f64::INFINITY;
    for w in points.windows(2) {
        let [a, b] = w else { continue };
        let (h, k) = (height(*a), height(*b));
        if h * k > 0.0 {
            continue;
        }
        let part = if h == k { 0.0 } else { h / (h - k) };
        least = least.min(off_section(plane, segs, *a + (*b - *a) * part));
    }
    let picked = if point_first { (sections.len() + 1).saturating_sub(*section) } else { section + 1 };
    least.is_finite().then(|| {
        KernelError::Invalid(format!("guide rail {} crosses section {picked}'s plane {least:.3} mm from its curves: {RAIL_OUTSIDE}", rail + 1))
    })
}

/// [`refusal`] of a loft that scx refused so; `None` for any other error.
pub(crate) fn rail_refusal(e: &scx_make::MakeError, count: usize, reversed: bool) -> Option<KernelError> {
    let scx_make::MakeError::Loft(scx_make::loft::LoftError::Refused(r)) = e else { return None };
    Some(refusal(r, count, reversed))
}

/// The matching's refusal as a sentence, sections numbered as the app gives them (`count` of
/// them, matched `reversed`), connectors and rails by their place in the lists, from 1.
pub(crate) fn refusal(r: &LoftRefusal, count: usize, reversed: bool) -> KernelError {
    let section = |s: usize| if reversed { count.saturating_sub(s) } else { s + 1 };
    let message = match *r {
        // Refused with its place (scx PF11666): the rail sizes the loft by how far it is from the middle.
        LoftRefusal::RailMeetsMiddle { span, place } => {
            let between = if span + 1 < count {
                let (a, b) = (section(span), section(span + 1));
                format!("between sections {} and {}", a.min(b), a.max(b))
            } else {
                format!("after section {}", section(span))
            };
            let p = sp(place);
            let (words, at) = crate::failure::location::place(
                format!(
                    "the guide rail crosses the middle of the loft {between}, at ({:.3}, {:.3}, {:.3}), so the loft would shrink to nothing there: bow the rail outwards, so that it stays on one side of the loft's middle",
                    p.x, p.y, p.z
                ),
                crate::failure::location::Site::point(p),
            );
            return KernelError::Invalid(words).at(at);
        }
        LoftRefusal::StepAtCorner { section: s, long, shown } => {
            let (cuts, doubt) = if shown { ("cuts", "") } else { ("may cut", ", and whether that shows could not be decided") };
            format!(
                "the guide rail {cuts} the corner at section {} by a step {} mm long{doubt}: place a section at each end of the step, or let the rail turn there at one point",
                section(s),
                crate::blend::trimmed_mm(long)
            )
        }
        LoftRefusal::ConnectorOffSection { connector, section: s } => format!(
            "loft connector {} has no point on section {} (no such piece, or a fraction outside 0 to 1): move the connector or remove it",
            connector + 1,
            section(s)
        ),
        LoftRefusal::OffSection { rail, section: s } => {
            format!("guide rail {} crosses section {}'s plane away from its curves: {RAIL_OUTSIDE}", rail + 1, section(s))
        }
        LoftRefusal::RailCrossing { rail, at: scx_make::loft::WireAt::Section(s), fault } => {
            let why = match fault {
                scx_make::RailFault::Short => "does not reach",
                scx_make::RailFault::Touches => "touches without crossing the plane of",
                scx_make::RailFault::Twice => "crosses more than once the plane of",
                scx_make::RailFault::InPlane => "lies in the plane of",
                scx_make::RailFault::TooNear => "runs too near to tell where it crosses the plane of",
                _ => "does not cross once the plane of",
            };
            let whole = match fault {
                scx_make::RailFault::Short => ": a rail has to run from the first section to the last, through every one",
                _ => "",
            };
            format!("guide rail {} {why} section {}{whole}", rail + 1, section(s))
        }
        LoftRefusal::CenterlineMissesPlane { section: s } => format!(
            "the loft's centerline does not reach a section's plane (section {}): it has to cross or touch the plane of every section",
            section(s)
        ),
        LoftRefusal::RailsMeet { section: s } => format!("the guide rails meet a section at the same point (section {})", section(s)),
        LoftRefusal::ConnectorsCoincide { first, second, section: s } => {
            format!("loft connectors {} and {} meet on section {} but not on every section: move one of them", first + 1, second + 1, section(s))
        }
        LoftRefusal::ConnectorsCross { first, second, section: s } => format!(
            "loft connectors {} and {} come round section {} in another order than round the first section, so the walls would cross: move one of them",
            first + 1,
            second + 1,
            section(s)
        ),
        LoftRefusal::ConnectorCrossesRail { connector, rail, section: s } => format!(
            "loft connector {} lies on the other side of guide rail {} on section {} than on the first section: move the connector",
            connector + 1,
            rail + 1,
            section(s)
        ),
        LoftRefusal::RailsCross { first, second, section: s } => {
            format!("guide rails {} and {} come round section {} in another order than round the first section", first + 1, second + 1, section(s))
        }
        LoftRefusal::ConnectorAtEnd { connector, section: s } => {
            format!("loft connector {} lies at the end of an open section {}: move the connector", connector + 1, section(s))
        }
        // scx PF6872: a loft whose wall would pass through itself, by how it does.
        LoftRefusal::Pinched { .. } => {
            "the loft would thin to nothing between its sections: move the sections or the end point, or add a section where it narrows".into()
        }
        LoftRefusal::TurnsOver { .. } => {
            "the loft would turn inside out between its sections, so its wall would cross itself: move or turn a section, or add one between them"
                .into()
        }
        // scx PF7471: a flat wall whose two sides change places. Any other crossing is of two walls,
        // which need not share an edge.
        LoftRefusal::WallsCross { how: scx_make::loft::Crossed::Width, .. } => {
            "a flat wall of the loft would turn over between its sections: turn or move a section, or add one between them".into()
        }
        // An angle held all along an end can carry the walls through each other at a narrow corner
        // (scx PF8131), so the advice on it is scx's own.
        LoftRefusal::WallsCross { how: scx_make::loft::Crossed::Walls, .. } => {
            "the loft walls cross between its sections: turn or move a section, or add a guide rail or a connector. Where an end asks an angle or a strength, a smaller one may keep them apart".into()
        }
        LoftRefusal::WallsCross { .. } => {
            "the loft walls cross between its sections: turn or move a section, or add a guide rail or a connector".into()
        }
        r => scx_make::loft::LoftError::Refused(r).to_string(),
    };
    KernelError::Invalid(message)
}

/// The refusal of connectors on sections with holes.
pub(crate) fn refuse_holes() -> KernelError {
    KernelError::Invalid("loft connectors are not taken on sections with holes yet: remove the connectors or the holes".into())
}

/// The refusal of an end angle or strength on sections with holes.
pub(crate) fn refuse_angle_holes() -> KernelError {
    KernelError::Invalid(
        "a loft through sections with holes takes no end angle or strength yet: set both ends back to angle 0 and strength 1, or remove the holes"
            .into(),
    )
}

/// The refusal of connectors on a loft along three or more guide rails.
pub(crate) fn refuse_many_rails() -> KernelError {
    KernelError::Invalid("loft connectors are not taken on a loft along three or more guide rails: remove the connectors or rails".into())
}

/// scx's refusal of a loft's ends in the app's words: its reason names the ends in the order the
/// loft is built, turned back when that is `reversed`.
pub(crate) fn leave_refused(e: &scx_make::MakeError, reversed: bool) -> Option<KernelError> {
    let scx_make::MakeError::Loft(l @ scx_make::loft::LoftError::Refused(_)) = e else { return None };
    let reason = l.to_string();
    let reason = if reversed {
        reason.replace("first section", "\u{1}").replace("last section", "first section").replace('\u{1}', "last section")
    } else {
        reason
    };
    Some(KernelError::Invalid(format!("loft: {reason}")))
}

/// scx's error in a loft section query, as the kernel's.
fn query_error(what: &str, e: scx_make::loft::LoftError) -> KernelError {
    match e {
        scx_make::loft::LoftError::Refused(LoftRefusal::NotFinite { .. } | LoftRefusal::PointOffSection { .. }) => {
            KernelError::Invalid(format!("{what}: a section or a point that is not finite, or a fraction not in 0 to 1"))
        }
        e => KernelError::Failed(format!("{what}: {e}")),
    }
}

/// The point of a loft section (`segs` on `plane`, as given) nearest `point`: its piece, the
/// fraction of that piece's own parameter, and how far it is (scx's
/// `scx_make::loft::loft_section_point`). `None` for a section with no pieces.
pub fn loft_section_point(plane: &Plane, segs: &[Seg2], point: Vec3) -> Result<Option<(LoftPoint, f64)>> {
    let section = section_of(plane, segs)?;
    let found = scx_make::loft::loft_section_point(&section, 0, xp(point)).map_err(|e| query_error("loft section point", e))?;
    Ok(found.map(|(p, d)| (LoftPoint { piece: p.segment, fraction: p.fraction }, d)))
}

/// The length along a loft section's outline polyline `points` at each of its points, from 0 at
/// the first, and whether it closes (scx's `scx_make::loft::outline_lengths`).
pub fn loft_outline_lengths(points: &[Vec3]) -> (Vec<f64>, bool) {
    let given: Vec<Point3> = points.iter().map(|p| xp(*p)).collect();
    scx_make::loft::outline_lengths(&given)
}

/// The place along a loft section's outline polyline `points` (its length from the first point;
/// `lengths` as [`loft_outline_lengths`] gives them) of its point nearest `point` (scx's
/// `scx_make::loft::outline_place`).
pub fn loft_outline_place(points: &[Vec3], lengths: &[f64], point: Vec3) -> f64 {
    let given: Vec<Point3> = points.iter().map(|p| xp(*p)).collect();
    scx_make::loft::outline_place(&given, lengths, xp(point))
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
/// none is found). `None` where no direction is found (scx's `scx_make::loft::end_arrows`).
pub fn loft_end_arrows(given: &LoftArrowsGiven) -> Option<(Vec3, Option<Vec3>)> {
    let ops = scx_make::loft::EndArrowsGiven {
        foot: xp(given.foot),
        other: given.other.map(xp),
        leaving: given.leaving.map(xv),
        normal: given.normal.map(xv),
        tangent: given.tangent.map(xv),
        outward: given.outward.map(xv),
        outline: given.outline.iter().map(|p| xp(*p)).collect(),
        lengths: given.lengths.to_vec(),
    };
    let arrows = scx_make::loft::end_arrows(&ops)?;
    Some((sv(*arrows.direction), arrows.side.map(|s| sv(*s))))
}

/// The angle (degrees) the pointer's ray (from `origin` along the unit `ray`) turns a loft end's
/// angle arrow to, in the plane through `foot` of the arrows' `direction` and `side`
/// ([`loft_end_arrows`]): 0 along `side`, negative towards `direction`. `None` where the ray runs
/// nearly in that plane (scx's `scx_make::loft::arrow_angle`).
pub fn loft_arrow_angle(origin: Vec3, ray: Vec3, foot: Vec3, direction: Vec3, side: Vec3) -> Option<f64> {
    scx_make::loft::arrow_angle(xp(origin), xv(ray), xp(foot), xv(direction), xv(side))
}

/// The point at `fraction` (0 to 1) of a curve given as `pieces` of equal share (scx's
/// `scx_make::loft::profile_point`).
pub fn profile_curve_point(pieces: &[Seg2], fraction: f64) -> Result<Vec2> {
    let segs = pieces.iter().map(segment_of).collect::<Result<Vec<_>>>()?;
    let p = scx_make::loft::profile_point(&segs, fraction).map_err(|e| query_error("curve point", e))?;
    Ok(Vec2::new(p.x, p.y))
}

/// The fraction (0 to 1) of a curve given as `pieces` of equal share nearest `point`, and how far
/// it is, searching piece `hint` alone where it is given (scx's `scx_make::loft::profile_fraction`).
/// `None` for no pieces.
pub fn profile_curve_fraction(pieces: &[Seg2], point: Vec2, hint: Option<usize>) -> Result<Option<(f64, f64)>> {
    let segs = pieces.iter().map(segment_of).collect::<Result<Vec<_>>>()?;
    scx_make::loft::profile_fraction(&segs, Point2::new(point.x, point.y), hint).map_err(|e| query_error("curve fraction", e))
}

/// The share of its size a railed loft or sweep is held to its rails within (behaviour decision 233).
/// SolidCraft held its solidcore lofts to 10⁻⁴.
const RAIL_SHARE: f64 = 1e-5;

/// The tolerance a railed loft or sweep is held to its rails within: [`RAIL_SHARE`] of the loft's
/// `size` (the diagonal of its sections' points, [`sections_size`]), but never below the document's
/// resolution (its zone), the tightest scx takes (`scx_make::loft::loft_guided` refuses one below it).
pub(crate) fn rail_tolerance(cx: &scx_brep::op::Cx<'_>, size: f64) -> std::result::Result<scx_num::units::Accuracy, scx_make::MakeError> {
    let zone = cx.doc.resolution().zone();
    let asked = if size.is_finite() { (size * RAIL_SHARE).max(zone.mm()) } else { f64::NAN };
    scx_num::units::Accuracy::new(scx_num::units::Length::from_mm(asked))
        .ok_or_else(|| scx_make::MakeError::from(scx_make::loft::LoftError::Refused(LoftRefusal::NotFinite { section: 0 })))
}

/// How far (mm) a guide rail handed over as points may lie off its curve in a loft of `size`: a
/// quarter of [`rail_tolerance`], which scx tells a rail's corners by, so that the points' own bends
/// aren't corners to it (scx row PF11294), and 0.01 at most.
fn rail_chord(size: f64) -> f64 {
    let zone = scx_num::units::Resolution::default().zone().mm();
    if size.is_finite() { (size * RAIL_SHARE).max(zone).min(4e-2) / 4.0 } else { 1e-2 }
}

/// [`rail_chord`] for the loft through planar `sections`.
pub fn loft_rail_chord<'a>(sections: impl IntoIterator<Item = (&'a Plane, &'a [Seg2])>) -> f64 {
    rail_chord(sections_size(sections))
}

/// [`rail_chord`] for the loft through `sections` some of which are 3D sketch curves.
pub fn space_loft_rail_chord(sections: &[crate::surfaces::SpaceLoftSection]) -> f64 {
    use crate::surfaces::SpaceLoftSection as S;
    rail_chord(points_size(sections.iter().flat_map(|s| match s {
        S::Planar { plane, segs } => segs.iter().flat_map(|seg| seg.polyline(1e-2)).map(|p| plane.to_world(p)).collect::<Vec<_>>(),
        S::Space(path) => path.points(),
    })))
}

/// The diagonal of the box around `points`: a loft's size for [`rail_tolerance`]. Zero for none.
pub(crate) fn points_size(points: impl IntoIterator<Item = Vec3>) -> f64 {
    let mut lo = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut hi = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for p in points {
        lo = Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        hi = Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    }
    if lo.x > hi.x { 0.0 } else { (hi - lo).len() }
}

/// The size of a loft through `sections` for [`rail_tolerance`]: the diagonal of their control
/// points (an arc's the box of its whole circle), as solidcore sized a railed loft.
pub(crate) fn sections_size<'a>(sections: impl IntoIterator<Item = (&'a Plane, &'a [Seg2])>) -> f64 {
    let mut points = Vec::new();
    for (plane, segs) in sections {
        let at = |p: Vec2| plane.origin + plane.x * p.x + plane.y * p.y;
        for seg in segs {
            match seg {
                Seg2::Line { a, b } => points.extend([at(*a), at(*b)]),
                Seg2::Arc { center, radius, .. } => {
                    let r = Vec2::new(*radius, *radius);
                    points.extend([at(*center - r), at(*center + r)]);
                }
                Seg2::Cubic { p0, p1, p2, p3 } => points.extend([*p0, *p1, *p2, *p3].map(at)),
                Seg2::Conic { a, apex, b, .. } => points.extend([*a, *apex, *b].map(at)),
                Seg2::Bezier { n, p } => points.extend(p.iter().take(usize::from(*n) + 1).map(|&q| at(q))),
            }
        }
    }
    points_size(points)
}

/// A guide rail polyline as scx's rail: the degree-1 NURBS curve through its points on their
/// chord lengths.
///
/// A rail runs from the first section to the last: one drawn the other way (its end on the first
/// section's plane, `first`, and its start away from it) is turned round.
pub(crate) fn rail_curve(points: &[Vec3], first: Option<&Plane>) -> Result<scx_nurbs::NurbsCurve<3>> {
    if points.len() < 2 {
        return Err(KernelError::Invalid("a guide rail needs two points at least".into()));
    }
    let turned: Vec<Vec3>;
    let points = match (first, points.first(), points.last()) {
        (Some(p), Some(a), Some(b)) if p.normal().dot(*b - p.origin).abs() < p.normal().dot(*a - p.origin).abs() => {
            turned = points.iter().rev().copied().collect();
            &turned[..]
        }
        _ => points,
    };
    let mut at = vec![0.0];
    for w in points.windows(2) {
        if let [a, b] = w {
            let step = (*b - *a).len();
            at.push(at.last().copied().unwrap_or(0.0) + step);
        }
    }
    let total = at.last().copied().unwrap_or(0.0);
    if !(total > 0.0 && total.is_finite()) {
        return Err(KernelError::Invalid("a guide rail of no length".into()));
    }
    let mut knots = vec![0.0];
    knots.extend(at.iter().map(|t| t / total));
    knots.push(1.0);
    let knots = scx_nurbs::KnotVector::new(1, knots).map_err(|e| KernelError::Invalid(format!("a guide rail: {e}")))?;
    scx_nurbs::NurbsCurve::new(knots, points.iter().map(|p| [p.x, p.y, p.z]).collect(), None)
        .map_err(|e| KernelError::Invalid(format!("a guide rail: {e}")))
}

/// The points the skin of the loft through `sections` (plane and segments, in the order given;
/// `joins[s]` its segments' joins, `rails` its guide rails, `shape` its connectors) pairs with
/// `point` on section `section`: one on every section, in the order given (scx's
/// `scx_make::loft::loft_paired_points`). `None` where the skin's pairing cannot be read there.
/// `ring`: a surface loft with both ends g0 ([`crate::loft_shown`]).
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
    if ring && closed && rails.is_empty() {
        crate::surfaces::refuse_ring_in_one_plane(sections)?;
    }
    let (connectors, _) = Pins { connectors: &shape.connectors, guides: &[] }.ops(false);
    let given = sections
        .iter()
        .enumerate()
        .map(|(k, (plane, chain))| {
            let flags: Vec<bool> =
                (0..chain.len()).map(|i| (closed || i > 0) && joins.get(k).and_then(|j| j.get(i)).copied().unwrap_or(false)).collect();
            Ok(section_of(plane, chain)?.with_joins(flags))
        })
        .collect::<Result<Vec<_>>>()?;
    let rails = rails.iter().map(|r| rail_curve(r, sections.first().map(|(p, _)| p))).collect::<Result<Vec<_>>>()?;
    // The pairing, which no end angle changes.
    let how = loft_by(shape.angle_rule).with_connectors(connectors);
    let asked = LoftSectionPoint { segment: point.piece, fraction: point.fraction };
    let paired = crate::scx::with_cx(|cx| scx_make::loft::loft_paired_points(&given, &how, &rails, section, asked, cx))
        .map_err(|e| make_error("loft pairing", e))?;
    Ok(paired.map(|points| points.into_iter().map(|p| LoftPoint { piece: p.segment, fraction: p.fraction }).collect()))
}

/// The body of an scx loft, with the history of a body made from sections (no operands): each
/// wall from every section segment it runs over, numbered section after section (`counts[k]`
/// segments on section `k`), and the caps.
pub(crate) fn loft_body(made: scx_make::Made<scx_make::loft::LoftFaces>, counts: &[usize]) -> Result<crate::body::Body> {
    use solidcraft_kernel_api::history::{Change, FaceOrigin, FaceProv};
    crate::validation::loft_warnings(&made.faces.warnings);
    let faces = made.faces;
    let mut held = crate::scx::ScxBody::hold(made.body);
    let (face_ids, edge_count) = (held.ids().faces.clone(), held.ids().edges.len());
    let mut origins: Vec<Vec<FaceOrigin>> = vec![Vec::new(); face_ids.len()];
    let mut add = |f: scx_brep::FaceId, o: FaceOrigin| {
        if let Some(list) = face_ids.binary_search(&f).ok().and_then(|i| origins.get_mut(i)) {
            list.push(o);
        }
    };
    if let Some(f) = faces.start {
        add(f, FaceOrigin::Cap { end: false });
    }
    if let Some(f) = faces.end {
        add(f, FaceOrigin::Cap { end: true });
    }
    for (j, f) in faces.walls.iter().enumerate() {
        let mut base = 0;
        for (on, c) in faces.sources.iter().zip(counts) {
            for s in on.get(j).into_iter().flatten() {
                add(*f, FaceOrigin::Profile { segment: base + s });
            }
            base += c;
        }
    }
    let history = solidcraft_kernel_api::HeldHistory {
        operands: 0,
        faces: origins
            .into_iter()
            .enumerate()
            .map(|(i, mut origins)| {
                origins.sort_unstable();
                origins.dedup();
                (i as u64, FaceProv { origins, change: Change::Generated })
            })
            .collect(),
        edges: (0..edge_count).map(|j| (j as u64, Vec::new())).collect(),
    };
    held.history = Some(history);
    Ok(crate::body::Body::of_scx(held).with_kernel_history(&[]))
}

#[cfg(test)]
mod tests {
    use solidcraft_geom::LINEAR_TOL;
    use solidcraft_values::Loop2;

    use super::*;

    /// Every loft names the rule its end angles are held by: scx's own `Loft::new`, `Loft::default`
    /// and `loft_sheet` hold them along the end without asking, so a call of one of them outside
    /// [`loft_by`] and [`sheet_by`] would change saved lofts in silence. This reads the source as
    /// text: a call through a renamed import (`use ... as ...`) would get past it.
    #[test]
    fn every_loft_names_its_angle_rule() {
        const SILENT: [&str; 4] = ["Loft::new(", "Loft::default(", "loft::Loft {", "loft::loft_sheet("];
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut dirs = vec![src];
        let mut calls = Vec::new();
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    // The code alone, up to a comment, and without the list above.
                    for line in text.lines().filter_map(|l| l.split("//").next()).filter(|l| !l.contains("SILENT")) {
                        // A function's own first line names what it returns before its `{`.
                        let line = if line.contains("fn ") { line.replace("-> scx_make::loft::Loft {", "") } else { line.to_owned() };
                        if SILENT.iter().any(|call| line.contains(call)) {
                            calls.push(format!("{}: {}", path.file_name().unwrap().to_string_lossy(), line.trim()));
                        }
                    }
                }
            }
        }
        calls.sort();
        assert_eq!(calls.len(), 2, "only `loft_by` and `sheet_by` call these: {calls:#?}");
        assert!(calls.iter().all(|c| c.starts_with("loft_shape.rs: ") && c.contains("rule.ops()")), "{calls:#?}");
    }

    /// The square of half side 10 with its sides bowed in by `bow`, in z = 0, and a circle of radius
    /// 5 at z = 20.
    fn bowed(bow: f64) -> Vec<(Plane, Loop2)> {
        let radius = (100.0 + bow * bow) / (2.0 * bow);
        let half = (10.0 / radius).det_asin();
        let up = std::f64::consts::FRAC_PI_2;
        let segs = (0..4)
            .map(|k| {
                let (x, y) = [(0.0, 1.0), (-1.0, 0.0), (0.0, -1.0), (1.0, 0.0)][k];
                let far = bow - 10.0 - radius;
                let turn = up * (1.0 + k as f64);
                Seg2::Arc { center: Vec2::new(x * far, y * far), radius, start: turn + half, sweep: -2.0 * half }
            })
            .collect();
        vec![(Plane::XY, Loop2 { segs }), (Plane::XY.offset(20.0), Loop2::circle(Vec2::ZERO, 5.0))]
    }

    fn lofted(sections: &[(Plane, Loop2)], angles: [f64; 2], angle_rule: LoftAngleRule) -> Result<crate::Body> {
        let count = sections.iter().map(|(_, l)| l.segs.len()).sum();
        let shape = LoftShape { leave: angles.map(|angle| LoftLeave { angle, strength: 1.0 }), angle_rule, ..LoftShape::default() };
        crate::loft_with_rails_shaped(sections, &vec![false; count], &[], crate::RailFit::Scale, &shape)
    }

    /// Held at every point of the end, the walls of a square whose sides bow in by 4 mm pass through
    /// each other at its narrow corners: refused, saying that a smaller angle may help. A loft saved
    /// before that rule still builds with the same numbers.
    #[test]
    fn walls_that_cross_for_their_end_angle_say_a_smaller_one_may_help() {
        let refused = lofted(&bowed(4.0), [15.0, 30.0], LoftAngleRule::AlongEnd).unwrap_err().to_string();
        assert!(refused.contains("the loft walls cross") && refused.contains("a smaller one may keep them apart"), "{refused}");
        for (angles, rule) in [([15.0, 30.0], LoftAngleRule::ControlPoints), ([0.0, 0.0], LoftAngleRule::AlongEnd)] {
            let body = lofted(&bowed(4.0), angles, rule).unwrap();
            assert!(body.validity().is_empty(), "{:?}", body.validity());
        }
    }

    /// A surface loft of open sections, an arc and a line above it, leaves the arc at the angle asked
    /// at every point of it, and with the older rule drifts off it between the control points.
    #[test]
    fn an_open_surface_loft_holds_its_angle_as_its_rule_says() {
        let (radius, half) = (26.0, (10.0_f64 / 26.0).det_asin());
        let up = std::f64::consts::FRAC_PI_2;
        let arc = Seg2::Arc { center: Vec2::new(0.0, -radius), radius, start: up + half, sweep: -2.0 * half };
        let line = Seg2::Line { a: Vec2::new(-5.0, 0.0), b: Vec2::new(5.0, 0.0) };
        let sections = [(Plane::XY, vec![arc]), (Plane::XY.offset(20.0), vec![line])];
        let made = |angle: f64, strength: f64, angle_rule: LoftAngleRule| {
            let leave = [LoftLeave { angle, strength }, LoftLeave::default()];
            let shape = LoftShape { leave, angle_rule, ..LoftShape::default() };
            crate::loft_sheet_shaped(&sections, &[vec![false], vec![false]], &[], crate::RailFit::Scale, true, &shape).unwrap()
        };
        // The angle the sheet leaves the arc in, about the arc's tangent, at 19 points of it.
        let leaves = |body: &crate::Body| -> Vec<f64> {
            (1..20)
                .map(|i| {
                    let (sin, cos) = (half * (f64::from(i) / 10.0 - 1.0)).det_sin_cos();
                    let n = body.face_normal_at(0, Vec3::new(radius * sin, radius * (cos - 1.0), 0.0)).unwrap().unwrap();
                    let into = Vec3::new(cos, -sin, 0.0).cross(n);
                    let into = if into.z < 0.0 { into * -1.0 } else { into };
                    into.dot(Vec3::new(sin, cos, 0.0)).det_atan2(into.z)
                })
                .collect()
        };
        // A strength alone leaves in the free sheet's direction, and is built by the same call as an angle.
        let free = leaves(&made(0.0, 1.5, LoftAngleRule::AlongEnd));
        // How far the turn from the free sheet is from 15 degrees, to either side, at most.
        let off = |rule| {
            let turned = leaves(&made(15.0, 1.0, rule));
            turned.iter().zip(&free).fold(0.0_f64, |most, (t, f)| most.max(((t - f).abs() - 15.0_f64.to_radians()).abs()))
        };
        // Half the arc's chord turned by this moves its end by the design's tolerance.
        let close = LINEAR_TOL / 10.0;
        assert!(off(LoftAngleRule::AlongEnd) < close, "{}", off(LoftAngleRule::AlongEnd));
        assert!(off(LoftAngleRule::ControlPoints) > 1e3 * close, "{}", off(LoftAngleRule::ControlPoints));
    }
}
