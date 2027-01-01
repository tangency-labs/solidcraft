//! Dogbone reliefs: the round bite a router bit cuts into an inside corner of a solid so that a
//! square part seats in it.
//!
//! Not upstream. A round bit of radius `r` cannot cut a sharp inside corner: it leaves a round of
//! radius `r` there, and a mating part with a square corner does not go in. A relief is a
//! cylinder of the bit's radius along a concave straight edge between two planar faces, placed so
//! that the bit reaches (or nearly reaches) the sharp corner. [`edge_relief`] decides, for one
//! such edge as the caller reads it from a solid, whether it is an inside corner and which
//! cylinder relieves it. For the caller's choice of edges, [`outward`] gives a planar face's
//! outward normal and [`Edge::lean`] how far an edge leans from the bit's axis.
//!
//! A corner is described from the void's side: `a` and `b` are the unit directions of its two
//! walls away from the edge, square to it, the void (where the bit runs) is the wedge between
//! them, of angle `θ` in (0, π), and the material is outside it. The styles:
//! - [`Style::Normal`]: the centre on the wedge's bisector, at `r` from the corner: the circle
//!   passes through the corner. Of all circles of radius `r` through the corner with their centre
//!   in the wedge, this one removes the least material (the area beyond the walls is
//!   `r² (π − θ − sin θ)`, smallest for the centre on the bisector).
//! - [`Style::Minimal`]: the centre on the bisector at `r + gap`: the bite stops `gap` short of
//!   the sharp corner, for a mating corner that is slightly broken. `gap = 0` is `Normal`.
//! - [`Style::TBone`]: the centre on one wall's line, at `r` from the corner: the circle passes
//!   through the corner and bites that wall. At θ ≥ 90° the bite stays in that wall (tangent to
//!   the other wall at θ = 90°), so the relief hides along one side; at a sharper corner it also
//!   bites the other wall.
//!
//! Every function checks its input and returns invalid input for a number that is
//! not finite or out of range; nothing here panics on input.

use crate::{Refused, Result};
use cad_geom::det::DetMath;
use solidcraft_kernel::api::record::brep::Surface;
use solidcraft_math::prelude::*;
use solidcraft_math::{UNIT_ZERO_SQ, Vec3};

const OP: &str = "dogbone";

/// The kernel's numeric zero: a length this small is no length (mm).
const EFF_ZERO: f64 = 1.0e-12;

/// The kernel's zone tolerance: two points this near are one (mm).
const ZONE_TOL_3D: f64 = 1.0e-5;

/// Largest radius, gap or extension past an open end accepted (mm): far past any real bit or
/// part.
const MAX_SIZE: f64 = 1.0e6;

/// Two unit directions closer to parallel than this (radians, or its sine) are in line: a turn
/// this small is no corner.
const STRAIGHT: f64 = 1.0e-9;

/// Two lengths that differ by at most this times the longer are equal. Lengths measured between
/// a record's points carry rounding of a few 10⁻¹⁶ of their size, far below this; a difference
/// above it is a nanometre per metre or more, which a design means.
const EQUAL_LENGTHS: f64 = 1.0e-9;

/// How far (radians) a corner may be more open than the largest angle relieved and still count as
/// at that angle: 0.01°. Below it the difference is a drawing artefact, not a shape (a wall drawn
/// to a rounded point, 24.495 for √600, leans 0.0028° off square), so a square pocket from such a
/// sketch, an import or a conversion is relieved with the default 90°. It holds for every largest
/// angle, a typed one too. Parting Draft takes the same 0.01° for a face that leans a hair back.
const ANGLE_SLACK: f64 = 0.01 * std::f64::consts::PI / 180.0;

/// Which wall a T-bone's bite is cut into.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    /// The longer of the two walls. Of two equally long walls, the one from which the void turns
    /// counter-clockwise about the edge's axis (see [`wedge_relief`]), so every corner of a
    /// square pocket bites the same way round.
    #[default]
    Longer,
    /// The shorter of the two walls; of two equally long walls, the one `Longer` does not take.
    Shorter,
}

/// Where the relief circle goes in its corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Style {
    /// On the bisector, through the corner.
    Normal,
    /// On the bisector, stopping `gap` short of the corner (`gap >= 0`).
    Minimal {
        /// How far short of the sharp corner the circle stops (mm).
        gap: f64,
    },
    /// On one wall's line, through the corner.
    TBone {
        /// Which wall the bite goes into.
        side: Side,
    },
}

/// What a relief is cut with and which corners get one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// The bit's radius (mm), positive.
    pub radius: f64,
    /// Where the circle goes.
    pub style: Style,
    /// The largest corner (void wedge) angle relieved, radians in (0, π]: a corner more open than
    /// this by more than 0.01° is skipped. π/2 relieves square and
    /// sharper corners.
    pub max_angle: f64,
}

impl Options {
    /// The options checked: a radius more than 0 and at most 10⁶ mm, a gap from 0 to 10⁶ mm, an
    /// angle in (0, π].
    ///
    /// # Errors
    /// invalid input naming the value out of range.
    pub fn checked(self) -> Result<Options> {
        if !(self.radius.is_finite() && self.radius > 0.0 && self.radius <= MAX_SIZE) {
            return Err(invalid("the bit's radius must be more than 0 and at most 10⁶ mm"));
        }
        if let Style::Minimal { gap } = self.style
            && !(gap.is_finite() && (0.0..=MAX_SIZE).contains(&gap))
        {
            return Err(invalid("the minimal style's gap must be at least 0 and at most 10⁶ mm"));
        }
        if !(self.max_angle.is_finite() && self.max_angle > 0.0 && self.max_angle <= std::f64::consts::PI) {
            return Err(invalid("the largest corner angle must be in (0°, 180°]"));
        }
        Ok(self)
    }
}

/// Why a corner gets no relief.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Skip {
    /// The corner is convex (an outside corner): a round bit cuts it sharp.
    Convex,
    /// The corner is more open than the largest angle relieved: `angle` is the corner's (void
    /// wedge's) angle in radians.
    TooOpen {
        /// The corner's angle (radians), in (0, π).
        angle: f64,
    },
    /// A minimal relief whose gap is so large that the circle reaches neither wall.
    Unreached,
    /// A face at a blind end leans over the corner so far that no relief fits above it: the
    /// relief would have to stop short of the end by the edge's whole length or more, or leave no
    /// more of it than the kernel's zone tolerance ([`ZONE_TOL_3D`]).
    Overhang,
    /// A face at an open end runs so nearly along the edge (within about `reach / 10⁶ mm` rad,
    /// `reach` how far the relief's section reaches from the edge line) that the relief would have
    /// to run on past that end by more than the largest size accepted, 10⁶ mm.
    TooLong,
}

/// A relief in a corner, in the corner's own terms: its circle's centre as an offset from the
/// corner point.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Wedge {
    /// The circle's centre less the corner point.
    centre: Vec3,
}

/// The relief of the inside corner whose walls leave it in unit directions `a` and `b`, the void
/// the wedge between them, walls `la` and `lb` long, along an edge in unit direction `axis` (only
/// a T-bone reads the lengths and the axis, to choose its side). The walls are those
/// [`edge_corner`] gives a concave corner: neither in line nor folded back onto each other.
///
/// Walls whose lengths are equal by [`EQUAL_LENGTHS`] are equally long, as a square pocket's
/// walls are by design. Of two equally long walls a T-bone's `Longer` takes the one from
/// which the void turns counter-clockwise (`(a × b) · up > 0` takes `a`), `up` being `axis` turned
/// so that its largest component (the first of equal ones) is positive: the choice depends on
/// neither the order of the faces nor the edge's direction in the record, and every corner of a
/// pocket cut along a coordinate axis bites the same way round, however the pocket is turned
/// about that axis.
///
/// # Errors
/// invalid input for options out of range, a direction or length that is not
/// finite, or walls in line.
fn wedge_relief(a: Vec3, b: Vec3, axis: Vec3, la: f64, lb: f64, options: &Options) -> Result<std::result::Result<Wedge, Skip>> {
    let o = options.checked()?;
    if !(a.is_finite() && b.is_finite() && axis.is_finite() && la.is_finite() && lb.is_finite()) {
        return Err(invalid("a corner's walls must be finite"));
    }
    let angle = {
        let (a_sq, b_sq) = (a.len2(), b.len2());
        if a_sq <= UNIT_ZERO_SQ || b_sq <= UNIT_ZERO_SQ {
            return Err(invalid("zero-length vector"));
        }
        let dot_prep = a.dot(b);
        let dot_squared = (dot_prep * dot_prep) / a_sq / b_sq;
        let dot = if dot_prep < 0.0 { -dot_squared.sqrt() } else { dot_squared.sqrt() };
        // `acos` loses digits near 0 and π: past `cos² = 0.81` the angle is read from the cross.
        if dot_squared < 0.81 {
            dot.det_acos()
        } else {
            let mag = (a.cross(b).len2() / a_sq / b_sq).sqrt();
            if dot < 0.0 { std::f64::consts::PI - mag.det_asin() } else { mag.det_asin() }
        }
    };
    if angle > o.max_angle + ANGLE_SLACK {
        return Ok(Err(Skip::TooOpen { angle }));
    }
    let r = o.radius;
    // a + b has length 2 cos(θ/2) > 0: the walls of a concave corner are not in line.
    let bisector = (a + b).unitized().ok_or_else(|| invalid("a corner's walls in line"))?;
    let centre = match o.style {
        Style::Normal => bisector * r,
        Style::Minimal { gap } => bisector * (r + gap),
        Style::TBone { side } => {
            let longer_is_a = if (la - lb).abs() <= EQUAL_LENGTHS * la.max(lb) { a.cross(b).dot(up(axis)) > 0.0 } else { la > lb };
            let a_first = match side {
                Side::Longer => longer_is_a,
                Side::Shorter => !longer_is_a,
            };
            (if a_first { a } else { b }) * r
        }
    };
    if !bites(centre, a, r) && !bites(centre, b, r) {
        return Ok(Err(Skip::Unreached));
    }
    Ok(Ok(Wedge { centre }))
}

/// The centre of the relief circle of the inside corner whose walls leave it in unit directions
/// `a` and `b` (the void the wedge between them), walls `la` and `lb` long, along an edge in unit
/// direction `axis`, as an offset from the corner point: what [`edge_relief`] places its cylinder
/// on, for a caller that builds its own corners (only a T-bone reads the lengths and the axis, to
/// choose its side; of two equally long walls `Longer` takes the one from which the void turns
/// counter-clockwise about `axis` turned to point up, see [`Side::Longer`]).
///
/// At a square corner: [`Style::Normal`] gives `r (a + b) / √2`, a T-bone `r` along the wall it
/// bites.
///
/// # Errors
/// Invalid input for options out of range, a direction or length that is not
/// finite, or walls in line.
pub fn corner_centre(a: Vec3, b: Vec3, axis: Vec3, la: f64, lb: f64, options: &Options) -> Result<std::result::Result<Vec3, Skip>> {
    Ok(wedge_relief(a, b, axis, la, lb, options)?.map(|w| w.centre))
}

/// `axis` turned so that its component of largest size (the first of equal ones) is positive.
fn up(axis: Vec3) -> Vec3 {
    let c = [axis.x, axis.y, axis.z];
    let mut big = c[0];
    for v in &c[1..] {
        if v.abs() > big.abs() {
            big = *v;
        }
    }
    if big < 0.0 { -axis } else { axis }
}

/// Whether the circle of radius `r` about `centre` (relative to the corner) bites the wall that
/// leaves the corner along unit `d`: the stretch of that ray inside the circle, its start clamped
/// to the corner, is longer than `√(8 r EFF_ZERO)`.
///
/// Biting is a matter of depth, not of angle. A stretch of length `L` goes at least `L² / (8 r)`
/// beyond the wall's line (the sagitta of a chord that long; a stretch clamped at the corner goes
/// deeper for its length), and at most `L² / r` when the centre's foot on the line lies on the
/// wall (where it does not, a circle of these styles passes through the corner and the stretch is
/// empty). So a longer stretch cuts deeper than the numeric zero tolerance [`EFF_ZERO`], and a
/// shorter one at most eight times that: the circle only touches the wall (a T-bone's other wall
/// at 90°, a minimal circle whose gap is within rounding of the largest that reaches), and a
/// cylinder tangent to a face is no cut to send to the boolean.
fn bites(centre: Vec3, d: Vec3, r: f64) -> bool {
    wall_chord(centre, d, r).is_some_and(|(near, far)| far - near > (8.0 * r * EFF_ZERO).sqrt())
}

/// The stretch of the wall that leaves a corner along unit `d` lying inside the circle of radius
/// `r` about `centre` (relative to the corner): `(near, far)`, distances from the corner along
/// `d`, `near` clamped to the corner (0) and `0 <= near <= far`. `None` when the circle misses
/// the wall's ray (its line, or the part of it behind the corner) or a number is not finite. A
/// circle that only touches the wall gives a stretch of length 0 (or within rounding of it).
///
/// For a circle through the corner on the bisector of a 90° corner this is `(0, r√2)` on each
/// wall; for a T-bone's at 90°, `(0, 2r)` on the wall it bites and `(0, 0)` on the other.
#[must_use]
pub fn wall_chord(centre: Vec3, d: Vec3, r: f64) -> Option<(f64, f64)> {
    // |s d - c|² = r²: s = h ± √(r² − p²), h = c·d the foot of the centre on the line and p
    // the centre's distance from it. (r − p)(r + p) from p, not h² − (|c|² − r²): a centre far
    // from the corner would lose the chord to cancellation.
    let h = centre.dot(d);
    let p = (centre - d * h).length();
    if !(h.is_finite() && p.is_finite() && r.is_finite()) {
        return None;
    }
    // Tangent (p = r within rounding, as a T-bone's centre on its other wall at 90°): a chord of
    // length 0 at the foot. Farther off, the circle misses the line.
    let root = if (p - r).abs() <= 4.0 * f64::EPSILON * r {
        0.0
    } else if p < r {
        ((r - p) * (r + p)).sqrt()
    } else {
        return None;
    };
    let far = h + root;
    if far < 0.0 {
        return None;
    }
    Some(((h - root).max(0.0), far))
}

/// A straight edge of a solid, by its two ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    /// The start point.
    pub start: Vec3,
    /// The end point.
    pub end: Vec3,
}

impl Edge {
    /// The point a relief or a skipped edge is reported by: the middle of the edge's ends.
    #[must_use]
    pub fn middle(&self) -> Vec3 {
        (self.start + self.end) * 0.5
    }

    /// How far the edge leans from the line of `axis` (radians, in [0, π/2]): 0 when it runs
    /// along `axis`, either way.
    ///
    /// # Errors
    /// invalid input for a point or an axis that is not finite, a zero-length edge
    /// or a zero axis.
    pub fn lean(&self, axis: Vec3) -> Result<f64> {
        let along = self.end - self.start;
        if !(along.is_finite() && axis.is_finite()) {
            return Err(invalid("an edge's points and the axis must be finite"));
        }
        let (Some(d), Some(a)) = (along.unitized(), axis.unitized()) else {
            return Err(invalid("a vector of zero length"));
        };
        let off = {
            let (d_sq, a_sq) = (d.len2(), a.len2());
            let dot_prep = d.dot(a);
            let dot_squared = (dot_prep * dot_prep) / d_sq / a_sq;
            let dot = if dot_prep < 0.0 { -dot_squared.sqrt() } else { dot_squared.sqrt() };
            if dot_squared < 0.81 {
                dot.det_acos()
            } else {
                let mag = (d.cross(a).len2() / d_sq / a_sq).sqrt();
                if dot < 0.0 { std::f64::consts::PI - mag.det_asin() } else { mag.det_asin() }
            }
        };
        Ok(off.min(std::f64::consts::PI - off))
    }
}

/// The outward unit normal of a planar face: its plane's natural normal (`S_u × S_v`), reversed
/// where the solid's shell uses the face against it (`forward` false). `None` where `surface` is
/// not a plane, or its axes are not finite or lie in line.
#[must_use]
pub fn outward(surface: &Surface, forward: bool) -> Option<Vec3> {
    let (du, dv) = match surface {
        Surface::Plane { u_axis, v_axis, .. } => (Vec3::from(*u_axis), Vec3::from(*v_axis)),
        Surface::PlaneThrough { origin, u_point, v_point } => {
            let o = Vec3::from(*origin);
            (Vec3::from(*u_point) - o, Vec3::from(*v_point) - o)
        }
        _ => return None,
    };
    let natural = du.cross(dv);
    if !natural.is_finite() {
        return None;
    }
    let n = natural.unitized()?;
    Some(if forward { n } else { -n })
}

/// A planar face along a straight edge, one wall of the corner there, as [`edge_relief`] reads
/// it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wall<'a> {
    /// The face's plane's normal pointing out of the material, as [`outward`] gives it (need not
    /// be unit).
    pub outward: Vec3,
    /// Whether the face lies on the left of the edge's direction (start to end) seen from the
    /// outward side: the face's boundary runs along the edge from start to end, counted with the
    /// face's own sense. For a face whose loops run counter-clockwise seen from its surface's
    /// natural normal, that is `loop runs start→end` == `the face's shell uses the natural
    /// normal`.
    pub left: bool,
    /// The face's other straight edges that meet the edge at an end (a pocket wall's edges on
    /// the floor and at the top): the wall is as long as the longest, 0 with none. Only a T-bone
    /// reads it, to choose its side.
    pub sides: &'a [Edge],
}

/// The cylinder a relief along a straight inside edge is cut with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReliefCylinder {
    /// The centre of its base circle.
    pub base: Vec3,
    /// Its unit axis, from the base.
    pub axis: Vec3,
    /// Its radius: the bit's.
    pub radius: f64,
    /// Its length along the axis.
    pub height: f64,
}

/// What [`edge_relief`] decides for a straight edge between two planar faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EdgeRelief {
    /// An inside corner: the cylinder that relieves it.
    Relief(ReliefCylinder),
    /// The faces continue each other: no corner.
    Smooth,
    /// A corner that gets no relief, and why.
    Skipped(Skip),
}

/// The relief of the straight edge `edge` between the planar faces `walls`, or why none. The
/// cylinder runs the edge's length, and on past an end where that end is open (see
/// [`extension`]): `ends[0]` (at the start) and `ends[1]` (at the end) are the outward normals of the other
/// faces at that end (`None` for one that is not planar), and an end is open when it has such
/// faces and every one is planar and faces on the way the edge runs past it (the top of a pocket,
/// the faces a slot runs through). A pocket's floor faces back along the edge (blind): there the
/// relief stops short of the end as far as its planar blind faces lean over the corner (see
/// [`pull_back`]), so its end disc lies on or above each of their planes and it cuts nothing
/// below a square or a tilted floor; when that leaves nothing of the edge, the corner is skipped
/// ([`Skip::Overhang`]). An open end whose face runs so nearly along the edge that the relief
/// would run on past it by more than 10⁶ mm skips the corner too ([`Skip::TooLong`]).
///
/// # Errors
/// invalid input for options out of range, a point or a normal that is not
/// finite, a zero-length edge, a zero normal or one along the edge.
pub fn edge_relief(edge: &Edge, walls: &[Wall<'_>; 2], ends: [&[Option<Vec3>]; 2], options: &Options) -> Result<EdgeRelief> {
    let o = options.checked()?;
    let directions = match edge_corner(edge, walls)? {
        EdgeCorner::Convex => return Ok(EdgeRelief::Skipped(Skip::Convex)),
        EdgeCorner::Smooth => return Ok(EdgeRelief::Smooth),
        EdgeCorner::Concave { walls } => walls,
    };
    let [wa, wb] = walls;
    let lengths = [wall_length(wa.sides)?, wall_length(wb.sides)?];
    let [at_start, at_end] = ends;
    // The relief's section, a circle of radius r about a centre r (r + gap for a minimal one)
    // from the edge line, lies within this of it.
    let reach = o.radius
        + match o.style {
            Style::Minimal { gap } => o.radius + gap,
            Style::Normal | Style::TBone { .. } => o.radius,
        };
    let extend = [extension(edge.end, edge.start, at_start, o.radius, reach)?, extension(edge.start, edge.end, at_end, o.radius, reach)?];
    if extend.iter().any(|e| *e > MAX_SIZE) {
        return Ok(EdgeRelief::Skipped(Skip::TooLong));
    }
    let cylinder = match relief_cylinder(edge, directions, lengths, extend, &o)? {
        Ok(cylinder) => cylinder,
        Err(skip) => return Ok(EdgeRelief::Skipped(skip)),
    };
    let [past_start, past_end] = extend;
    // The circle's centre less the edge's points (square to the edge).
    let centre = cylinder.base + cylinder.axis * past_start - edge.start;
    // How far the relief stops short of each blind end (an open end runs on past it).
    let short_of = |past: f64, there: Vec3, here: Vec3, faces: &[Option<Vec3>]| {
        if past > 0.0 { Ok(0.0) } else { pull_back(there, here, faces, centre, o.radius) }
    };
    let before = short_of(past_start, edge.end, edge.start, at_start)?;
    let after = short_of(past_end, edge.start, edge.end, at_end)?;
    let height = cylinder.height - before - after;
    // Within the kernel's zone tolerance the end discs are one: no room left, and a cylinder that
    // short is a sliver, no cut to send to the boolean.
    if height <= ZONE_TOL_3D {
        return Ok(EdgeRelief::Skipped(Skip::Overhang));
    }
    Ok(EdgeRelief::Relief(ReliefCylinder { base: cylinder.base + cylinder.axis * before, height, ..cylinder }))
}

/// How far a relief must stop short of the blind end `here` of an edge whose other end is
/// `there`, `faces` the outward normals of the faces at `here` other than the walls (`None` for
/// one that is not planar: it is not read), for a relief whose circle (radius `radius`) has its
/// centre `centre` from the edge line, square to the edge: so far that its end disc lies on or
/// above the plane of every planar blind face (see [`end_slope`]; open faces lean away and need
/// nothing). With `d` the unit direction towards `here`, a face's unit outward normal `n`,
/// `rise = d·n` (at most 0 for a blind face) and `n⊥ = n − d·rise` (its tilt, `|n⊥| = sin β`),
/// the disc's lowest point sits `t·|rise| + n⊥·centre − radius·|n⊥|` above the plane when the
/// relief stops `t` short, so `t = max(0, radius·|n⊥| − n⊥·centre) / |rise|`: 0 at a square
/// end, at most `reach · tan β` for a circle within `reach` of the edge line. A face along the
/// edge (`|rise|` at most [`STRAIGHT`]) is not read: no pull-back moves the relief off its plane.
///
/// # Errors
/// As [`end_slope`].
fn pull_back(there: Vec3, here: Vec3, faces: &[Option<Vec3>], centre: Vec3, radius: f64) -> Result<f64> {
    let along = here - there;
    if !centre.is_finite() {
        return Err(invalid("points and normals must be finite"));
    }
    let mut back: f64 = 0.0;
    for outward in faces.iter().flatten() {
        if end_slope(there, here, *outward)?.is_some() {
            continue;
        }
        // `end_slope` checked both vectors: finite and not zero.
        let (Some(d), Some(n)) = (along.unitized(), outward.unitized()) else {
            return Err(invalid("a vector of zero length"));
        };
        let rise = d.dot(n);
        // A face along the edge (a wall split at the end, say) does not bound the relief's end:
        // stopping short moves nothing off its plane, which the relief beside the edge meets the
        // same way along its whole length.
        if rise.abs() <= STRAIGHT {
            continue;
        }
        let tilt = n - d * rise;
        let lift = radius * tilt.length() - tilt.dot(centre);
        back = back.max(lift.max(0.0) / rise.abs());
    }
    Ok(back)
}

/// What a straight edge between two planar faces is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum EdgeCorner {
    /// An outside edge: the material's angle there is less than 180°.
    Convex,
    /// The faces continue each other: no corner.
    Smooth,
    /// An inside edge: the walls' directions away from it (unit, square to the edge, along each
    /// face, in the order the faces were given).
    Concave {
        /// The walls' directions.
        walls: [Vec3; 2],
    },
}

/// Whether `edge` between `walls` is an inside (concave) corner, and if so, its walls'
/// directions.
///
/// # Errors
/// invalid input for a point or normal that is not finite, a zero-length edge, a
/// zero normal or one along the edge.
fn edge_corner(edge: &Edge, walls: &[Wall<'_>; 2]) -> Result<EdgeCorner> {
    let along = edge.end - edge.start;
    if !(along.is_finite() && walls.iter().all(|w| w.outward.is_finite())) {
        return Err(invalid("an edge's points and its faces' normals must be finite"));
    }
    let t = along.unitized().ok_or_else(|| invalid("an edge of zero length"))?;
    let [fa, fb] = walls;
    let (na, nb) = (
        fa.outward.unitized().ok_or_else(|| invalid("a face normal of zero length"))?,
        fb.outward.unitized().ok_or_else(|| invalid("a face normal of zero length"))?,
    );
    // Into each face, square to the edge: n × t on the face's left of t, the other way on its right.
    let wall = |n: Vec3, left: bool| {
        let w = n.cross(t);
        if left { w } else { -w }
    };
    let (Some(wa), Some(wb)) = (wall(na, fa.left).unitized(), wall(nb, fb.left).unitized()) else {
        return Err(invalid("a face normal along its edge"));
    };
    // Going along face a away from the edge: in front of face b's plane (the void's side) at an
    // inside edge, behind it (in the material) at an outside one.
    let side = wa.dot(nb);
    if side.abs() <= STRAIGHT {
        return Ok(EdgeCorner::Smooth);
    }
    if side < 0.0 {
        return Ok(EdgeCorner::Convex);
    }
    Ok(EdgeCorner::Concave { walls: [wa, wb] })
}

/// How long a wall is beside an edge: the longest of its `sides`, 0 with none.
///
/// # Errors
/// invalid input for a point that is not finite.
fn wall_length(sides: &[Edge]) -> Result<f64> {
    let mut longest = 0.0;
    for side in sides {
        if !(side.start.is_finite() && side.end.is_finite()) {
            return Err(invalid("a wall's edges must be finite"));
        }
        let l = side.start.distance(side.end);
        if l > longest {
            longest = l;
        }
    }
    Ok(longest)
}

/// How far a relief runs past the end `here` of an edge whose other end is `there`, `faces` the
/// outward normals of the faces at `here` other than the walls (`None` for one that is not
/// planar), for a relief whose section lies within `reach` of the edge line: 0 unless there is a
/// face and every one is open (see [`end_slope`]; a pocket's floor is blind). Past an open end, a
/// face tilted `β` from square to the edge falls back towards the material by `reach · tan β` at
/// `reach` from the edge line, so the relief runs `radius` beyond the steepest face's fall: its
/// cap clears every end face by at least `radius` along the edge, and a square end gets `radius`.
///
/// # Errors
/// As [`end_slope`].
fn extension(there: Vec3, here: Vec3, faces: &[Option<Vec3>], radius: f64, reach: f64) -> Result<f64> {
    let mut steepest: Option<f64> = None;
    for outward in faces {
        let Some(outward) = outward else {
            return Ok(0.0);
        };
        let Some(slope) = end_slope(there, here, *outward)? else {
            return Ok(0.0);
        };
        steepest = Some(steepest.map_or(slope, |s| s.max(slope)));
    }
    Ok(steepest.map_or(0.0, |slope| radius + reach * slope))
}

/// Whether the end `here` of a straight edge (its other end `there`) is open, and how steep its
/// face is: the face there, with outward normal `outward`, is open when it faces on the way the
/// edge runs past `here`, so a relief may run on through empty space (a pocket's floor faces back
/// along the edge: blind, `None`). For an open face, `tan β`, `β` its tilt from square to the
/// edge: how far the face falls back along the edge per unit of distance from the edge line.
///
/// # Errors
/// invalid input for a point or vector that is not finite, a zero-length edge or
/// a zero normal.
fn end_slope(there: Vec3, here: Vec3, outward: Vec3) -> Result<Option<f64>> {
    let along = here - there;
    if !(along.is_finite() && outward.is_finite()) {
        return Err(invalid("points and normals must be finite"));
    }
    let (Some(d), Some(n)) = (along.unitized(), outward.unitized()) else {
        return Err(invalid("a vector of zero length"));
    };
    let rise = d.dot(n);
    if rise <= STRAIGHT {
        return Ok(None);
    }
    Ok(Some((n - d * rise).length() / rise))
}

/// The relief cylinder of the inside `edge` with walls in directions `walls` (from
/// [`edge_corner`]), `lengths` long (a T-bone's side), running the edge's length plus `extend[0]`
/// past its start and `extend[1]` past its end (0 at a blind end); or why none.
///
/// # Errors
/// invalid input for options or an extension out of range, a point that is not
/// finite or a zero-length edge.
fn relief_cylinder(
    edge: &Edge,
    walls: [Vec3; 2],
    lengths: [f64; 2],
    extend: [f64; 2],
    options: &Options,
) -> Result<std::result::Result<ReliefCylinder, Skip>> {
    let o = options.checked()?;
    let extensions = extend.iter().all(|e| e.is_finite() && (0.0..=MAX_SIZE).contains(e));
    let along = edge.end - edge.start;
    if !(edge.start.is_finite() && along.is_finite() && extensions) {
        return Err(invalid("an edge's points and extensions must be finite (extensions at least 0)"));
    }
    let l = along.length();
    let axis = along.unitized().ok_or_else(|| invalid("an edge of zero length"))?;
    let [wa, wb] = walls;
    let [la, lb] = lengths;
    let w = match wedge_relief(wa, wb, axis, la, lb, &o)? {
        Ok(w) => w,
        Err(skip) => return Ok(Err(skip)),
    };
    let [before, after] = extend;
    Ok(Ok(ReliefCylinder { base: edge.start + w.centre - axis * before, axis, radius: o.radius, height: l + before + after }))
}

fn invalid(reason: &'static str) -> Refused {
    Refused::invalid(OP, reason)
}

#[cfg(test)]
#[path = "dogbone_tests.rs"]
mod tests;
