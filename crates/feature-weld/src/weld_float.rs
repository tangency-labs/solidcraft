//! Floating welds (T79): a fillet or groove weld along a sketched path, with no part at all: a
//! sketch's curves, a 3D sketch's, or construction lines. The section is the kernel's
//! fill of the channel ([`fill_channel`]), as on a part; it is carried along the path piece by
//! piece, a line extruded and an arc turned about its axis, so every piece is exact; pieces that
//! carry on one another tangent are swept along together as one body (the kernel's sweep along
//! lines and arcs, exact too).
//!
//! SolidCraft's own: solidcore and solidcore-ops hold no weld (bherbruck on #18409). Nothing here
//! reads or writes a part. A spot weld needs nothing new to float: [`crate::weld_spot::spot_weld`]
//! takes a point and a normal, no part (a sketch point and the sketch's normal).
//!
//! | Rust              | What it is                                                          |
//! |-------------------|---------------------------------------------------------------------|
//! | [`FloatSection`]  | The weld's section: a fillet's legs, or a groove's two walls         |
//! | [`groove_sections`] | A groove's walls from its shape and ISO 9692-1:2004 Tables 1 and 2   |
//! | [`float_weld`]    | The weld carried along the path                                      |
//! | [`FloatWeld`]     | What [`float_weld`] gives: one body per weld, the fill, the notes    |
//! | [`FloatNote`]     | What the weld tool tells the user about a weld that built            |
//! | [`FloatRefusal`]  | Why a path or section is refused                                     |
//!
//! # The frame
//!
//! At the path's start the section lies in the plane square to the path: `y` is `up` (the
//! sketch's normal by default, Q19), `x` is `up × tangent`, left of the path seen from `up`'s tip
//! (Q181), so `x × y` is the path's direction. A line keeps the frame; an arc turns it with the
//! path. Where two pieces meet at an angle (a corner), the frame turns about the line square to
//! both pieces, by the angle between them, and the part of the section that turn moves forward
//! is turned with it: on the outside of the bend that closes the gap (wrapped round, Q03 a), on the
//! inside nothing is added and the pieces' overlap is united (Q182, Q198). A path that doubles back
//! on itself (a U-turn) has no line to turn about: the weld is split there into two (Q182) and the
//! frame carries on unchanged. A part of a path (From/To, a shaped end, a tack) stands as the whole
//! weld does there ([`up_at`]): a 3D sketch's path may have turned out of its first plane by then.
//!
//! # Free curves
//!
//! A sketch's spline or conic (W16, Q200) is carried along lines and arcs proved to lie within
//! [`FREE_CURVE_TOL`] of it, both ways ([`Seg2ArcFit::fit_arcs_within`], certified, with no limit
//! on their number): the joints between them are tangent, or turn too little to move the section
//! by the zone tolerance (where the fit takes a chord for an arc of a vast radius), so the weld runs
//! on round it with no corner, swept along them as one body (a long, wiggly spline is hundreds of
//! arcs, which the kernel would not unite piece by piece). The kernel's sweep along the curve itself is fitted,
//! not proved, so it is not used.
//!
//! A run of many such pieces is swept as one smooth solid, a face for each side of the section
//! along all of it ([`sweep_smooth`]), within [`SMOOTH_TOL`] of the pieces' own sweep: the exact
//! sweep makes a face a side for every piece, and along a long spline's hundreds of arcs took
//! seconds and drew a line across the bead at each.
//!
//! A 3D sketch's spline that lies in a plane is the same sketch curve on it ([`PathSeg::flat`]) and
//! is followed as one; one that does not is followed by arcs in space, proved the same way
//! ([`cad_geom::arc_fit::fit_arcs`]). Along them the section turns only as the path does (it is
//! never twisted about the path).
//!
//! # Not covered
//!
//! A smooth closed 3D path of few pieces that leaves its plane comes back to its start with the
//! section turned about the path, and the weld's two ends do not match there (one of many pieces has
//! that turn taken back evenly along it): shortcut: no check. An overlap at a corner longer than the pieces beside it is united like any other,
//! with no notice (Q199 asks for one): shortcut: no check of a piece's length against its
//! corners' overlap, add one if such a path turns up.

use cad_geom::det::DetMath;
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{
    Body, BoolOp, ChannelFill, FillFailure, FillOptions, KernelError, PathEnd, PathSeg, affine, boolean, extrude_planar_regions, fill_channel,
    half_space, planar_regions_boolean, profiles, revolve_whole, sweep, sweep_smooth, union_all,
};

/// A floating weld's section, in the plane square to the path at its start (`x` left of the path,
/// `y` up, as in the module's docs).
#[derive(Debug, Clone, PartialEq)]
pub enum FloatSection {
    /// A fillet: its first leg `legs[0]` along `x` (in the sketch's plane), its second `legs[1]`
    /// at `angle` (radians, between 0 and pi; pi / 2 by default) from the first toward `y` (Q183).
    /// `flip_side` puts the first leg on the path's right, `flip_up` the second below the plane.
    Fillet { legs: [f64; 2], angle: f64, flip_side: bool, flip_up: bool },
    /// A groove between two sketched walls, `[left, right]`, each a chain of lines and arcs from
    /// its toe as [`fill_channel`] takes them; the depth along `-depth_normal` where it is given.
    Groove { walls: [Vec<Seg2>; 2], depth_normal: Option<Vec2> },
}

/// What [`float_weld`] gives.
#[derive(Debug)]
pub struct FloatWeld {
    /// One body per weld: one, or more where the path doubles back on itself (each U-turn splits).
    pub welds: Vec<Body>,
    /// The section's fill: its region (in the start's frame), its depths, what a caller may report.
    pub fill: ChannelFill,
    /// What the weld tool tells the user (Q199: unusual corners only).
    pub notes: Vec<FloatNote>,
}

/// What the weld tool tells the user about a floating weld that built.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum FloatNote {
    /// At joint `joint` (between piece `joint - 1` and piece `joint`; 0 where a closed path meets
    /// its start) the path turns `angle`
    /// radians out of the section's plane (a 3D sketch's corner): the section was carried round.
    CornerOutOfPlane { joint: usize, angle: f64 },
    /// At joint `joint` the path doubles back on itself: the weld is split there into two.
    UTurn { joint: usize },
}

/// Why a floating weld is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum FloatRefusal {
    /// Input the weld cannot take.
    #[error("{0}")]
    Invalid(&'static str),
    /// Piece `joint` does not start where piece `joint - 1` ends.
    #[error("piece {joint} of the path does not start where the piece before it ends")]
    NotJoined { joint: usize },
    /// Piece `piece` is a free curve no lines and arcs were proved to follow (one that is not finite
    /// or has no length, or a conic whose weight is not positive).
    #[error("piece {piece} of the path is a curve no lines and arcs were proved to follow")]
    FreeCurve { piece: usize },
    /// Arc `piece` turns tighter than the section reaches toward its centre: its `radius` is no
    /// more than `reach`, so the section would cross the arc's axis.
    #[error(
        "the path has a bend of radius {radius:.2} mm, tighter than the weld reaches toward its centre ({reach:.2} mm): make the weld smaller or the bend wider"
    )]
    ArcTighterThanSection { piece: usize, radius: f64, reach: f64 },
    /// The section cannot be filled as asked ([`FillFailure`]); `fit` is the nearest size that
    /// builds, where there is one.
    #[error("the weld's section cannot be filled as asked: {why}{}", fit.map(|f| format!("; {f:.2} mm builds")).unwrap_or_default())]
    Fill { why: FillFailure, fit: Option<f64> },
    /// The kernel refused a number, in its words.
    #[error(transparent)]
    Profile(#[from] profiles::ProfileRefused),
    /// A placement call refused its numbers, in the kernel's words.
    #[error(transparent)]
    Placement(#[from] affine::AffineRefused),
    /// A kernel call failed.
    #[error(transparent)]
    Kernel(#[from] KernelError),
}

type Result<T> = std::result::Result<T, FloatRefusal>;

/// How far (mm) a run of many pieces swept smoothly may stray from the pieces' exact sweep: the
/// kernel's fit tolerance, as the pieces themselves may from their curve.
const SMOOTH_TOL: f64 = FREE_CURVE_TOL;

/// The fewest pieces a run is swept smoothly for: a few drawn lines and arcs keep their own exact
/// faces (planes, cylinders, cones).
const SMOOTH_PIECES: usize = 8;

/// How closely a floating weld follows a sketch's spline or conic, flat or 3D (mm): the lines and arcs it is
/// carried along are proved to lie within this of the curve, both ways. The planar fit's
/// tolerance, as sheet metal's and DXF's arcs are fitted.
pub const FREE_CURVE_TOL: f64 = solidcraft_kernel::PLANAR_FIT_TOL;

/// The weld of `section` along `path` (lines, arcs and sketch curves, each starting where the one
/// before ends; a sketch's spline or conic is followed within [`FREE_CURVE_TOL`]),
/// its frame's `up` at the path's start (the sketch's normal, or a direction the user picked for a
/// 3D sketch; need not be unit or square to the path, only not along it), filled as `options`
/// asks. Nothing is read or written but the path.
///
/// # Errors
/// [`FloatRefusal::Invalid`] for an empty path, a piece of no length, an `up` along the path, legs
/// or an angle out of range; [`FloatRefusal::NotJoined`]; [`FloatRefusal::FreeCurve`];
/// [`FloatRefusal::ArcTighterThanSection`]; [`FloatRefusal::Fill`] with the size that builds; the
/// kernel's refusals otherwise.
pub fn float_weld(path: &[PathSeg], up: [f64; 3], section: &FloatSection, options: &FillOptions) -> Result<FloatWeld> {
    if path.is_empty() {
        return Err(FloatRefusal::Invalid("a floating weld needs a path"));
    }
    // every piece a line or an arc; `from[i]` is the piece of `path` piece `i` follows
    let (path, from) = &lines_and_arcs(path)?;
    let from = |i: usize| from.get(i).copied().unwrap_or(i);
    let fill = fill_section(section, options)?;
    let region = fill.region.clone();
    let zone = profiles::zone_tolerance()?;
    let mut welds = Vec::new();
    let mut notes = Vec::new();
    let mut bodies: Vec<Body> = Vec::new();
    // the pieces since the last corner, each with its section's plane: swept as one body
    let mut run: Vec<(PathSeg, Plane)> = Vec::new();
    // the frame at the end of the piece before: where it ends, its direction, up
    let mut before: Option<(Vec3, Vec3, Vec3)> = None;
    // where the path starts and its direction there, to close a path that ends where it starts
    let mut first: Option<(Vec3, Vec3)> = None;
    for (i, piece) in path.iter().enumerate() {
        let (start, tangent) = match *piece {
            PathSeg::Line { a, b } if len(b - a) > zone => (a, b - a),
            PathSeg::Line { .. } => return Err(FloatRefusal::Invalid("a path piece of no length")),
            PathSeg::Arc { a, center, axis, angle } => (a, arc_tangent(a, center, axis, angle)?),
            PathSeg::Curve { .. } | PathSeg::Bezier(_) => return Err(FloatRefusal::FreeCurve { piece: from(i) }),
        };
        let up_here = match before {
            None => {
                // refused where `up` has no part square to the path
                affine::frame_axes(tangent.into(), up).map_err(|_| FloatRefusal::Invalid("an up direction along the path"))?;
                Vec3::from(up)
            }
            Some((end, t_before, n_before)) => {
                if len(start - end) > zone {
                    return Err(FloatRefusal::NotJoined { joint: from(i) });
                }
                let [t, _] = affine::orthonormal_axes(tangent.into(), n_before.into())?;
                match corner(&region, end, t_before, n_before, t.into(), zone)? {
                    Corner::Straight => n_before,
                    Corner::UTurn => {
                        notes.push(FloatNote::UTurn { joint: from(i) });
                        bodies.extend(run_bodies(&region, &std::mem::take(&mut run))?);
                        welds.push(united(&bodies)?);
                        bodies.clear();
                        n_before
                    }
                    Corner::Turned { up, fill, out_of_plane } => {
                        bodies.extend(run_bodies(&region, &std::mem::take(&mut run))?);
                        bodies.extend(fill);
                        if let Some(angle) = out_of_plane {
                            notes.push(FloatNote::CornerOutOfPlane { joint: from(i), angle });
                        }
                        up
                    }
                }
            }
        };
        let [t, n] = affine::orthonormal_axes(tangent.into(), up_here.into())?;
        let (t, n): (Vec3, Vec3) = (t.into(), n.into());
        first.get_or_insert((start, t));
        let plane = Plane { origin: start, x: left_of(t, n)?, y: n };
        match *piece {
            PathSeg::Line { b, .. } => before = Some((b, t, n)),
            PathSeg::Arc { a, center, axis, angle } => {
                let radius = len(a - center);
                let centre = plane.to_local(center);
                let reach = reach(&region, Vec2::new(centre.x / radius, centre.y / radius))?;
                if reach >= radius - zone {
                    return Err(FloatRefusal::ArcTighterThanSection { piece: from(i), radius, reach });
                }
                let turn = affine::rotation([0.0; 3], axis.into(), angle)?;
                let end = affine::apply_point(&affine::rotation(center.into(), axis.into(), angle)?, a.into());
                before = Some((end.into(), affine::apply_point(&turn, t.into()).into(), affine::apply_point(&turn, n.into()).into()));
            }
            PathSeg::Curve { .. } | PathSeg::Bezier(_) => return Err(FloatRefusal::FreeCurve { piece: from(i) }),
        }
        run.push((*piece, plane));
    }
    bodies.extend(run_bodies(&region, &run)?);
    // a closed path (a sketched rectangle) turns at its start too
    if let (Some((end, t, n)), Some((start, first_t))) = (before, first)
        && path.len() > 1
        && len(end - start) <= zone
        && let Corner::Turned { fill, out_of_plane, .. } = corner(&region, end, t, n, first_t, zone)?
    {
        bodies.extend(fill);
        if let Some(angle) = out_of_plane {
            notes.push(FloatNote::CornerOutOfPlane { joint: 0, angle });
        }
    }
    welds.push(united(&bodies)?);
    Ok(FloatWeld { welds, fill, notes })
}
/// A groove's preparation (ISO 9692-1:2004 Tables 1 and 2).
struct Preparation {
    /// The flank's angle from square to the plates (degrees): β, or half of a V's α.
    flank: f64,
    /// The root gap `b` (mm).
    gap: f64,
    /// The root face `c` (mm), the whole of it for a groove prepared from both faces.
    root_face: f64,
    /// The radius at a U's or J's root (mm).
    radius: Option<f64>,
    /// Both plates prepared (V, Y, U, X, double U), or the left one only (bevel, half-Y, J, K,
    /// double J); none: square.
    both: Option<bool>,
    /// Prepared from both faces (X, K, double U, double J; Table 2), each to half the plates'
    /// thickness less half the root face (`h ≈ t/2`, `h = (t - c)/2`).
    double: bool,
}

/// What a floating groove is asked to be ([`groove_sections`]), in millimetres and degrees; what
/// is None is the groove's own.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GrooveAsked {
    /// The root gap `b`.
    pub gap: Option<f64>,
    /// A V's, Y's or X's opening α, the β of the rest.
    pub angle: Option<f64>,
    /// The root face `c`.
    pub root_face: Option<f64>,
    /// The radius `R` at a U's or J's root.
    pub radius: Option<f64>,
}

/// A floating groove's dimensions with nothing left unsaid ([`groove_dims`]), in millimetres and
/// degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrooveDims {
    pub gap: f64,
    /// As [`GrooveAsked::angle`]; none for a square or a flare groove.
    pub angle: Option<f64>,
    /// The included angle its symbol writes (ISO 2553:2019 6.3): both plates' flanks together.
    pub included: Option<f64>,
    /// None for a square or a flare groove.
    pub root_face: Option<f64>,
    /// A U's or a J's only.
    pub radius: Option<f64>,
    /// How wide it opens at the plates' surface.
    pub width: f64,
}

/// The plates' thickness (a flare groove's rounds' diameter) a floating groove opens with before
/// one is typed, so it builds: inside the thickness ISO 9692-1:2004 Tables 1 and 2 give each
/// groove for, and a plain 10 for the rest.
pub fn basic_depth(groove: &str) -> f64 {
    match groove {
        "square" => 6.0,
        "u" => 15.0,
        "j" | "x" | "k" => 20.0,
        "uu" | "jj" => 40.0,
        _ => 10.0,
    }
}

/// The dimensions of the groove `groove` in plates `depth` thick, as `asked` ([`groove_sections`]).
///
/// # Errors
/// As [`groove_sections`]'s.
pub fn groove_dims(groove: &str, depth: f64, asked: &GrooveAsked) -> Result<GrooveDims> {
    // read as drawn, hanging below the plane (flip_up), so its walls are not mirrored
    let sections = groove_sections(groove, depth, asked, false, true)?;
    let Some(FloatSection::Groove { walls: [left, right], .. }) = sections.first() else {
        return Err(FloatRefusal::Invalid("an unknown groove"));
    };
    // each wall is listed from its toe on the plates' surface
    let toe = |wall: &[Seg2]| wall.first().map(|seg| seg.start().x).ok_or(FloatRefusal::Invalid("a groove with no walls"));
    let width = toe(right)? - toe(left)?;
    if crate::weld::FLARE_GROOVES.contains(&groove) {
        return Ok(GrooveDims { gap: asked.gap.unwrap_or(0.0), angle: None, included: None, root_face: None, radius: None, width });
    }
    let p = preparation(groove, depth, asked)?;
    let cut = p.both.is_some();
    // a V's, Y's or X's α opens both plates; a U's β is each plate's own
    let opens = if p.both == Some(true) { 2.0 } else { 1.0 };
    Ok(GrooveDims {
        gap: p.gap,
        angle: cut.then_some(if p.radius.is_none() { opens * p.flank } else { p.flank }),
        included: cut.then_some(opens * p.flank),
        root_face: cut.then_some(p.root_face),
        radius: p.radius,
        width,
    })
}

/// The angle (as [`GrooveAsked::angle`]) that opens the groove `groove` to `width` at the plates'
/// surface, the rest of `asked` as it is.
///
/// # Errors
/// [`FloatRefusal::Invalid`] for a square or a flare groove, whose width no angle sets, or a width
/// no angle gives; as [`groove_dims`]'s otherwise.
pub fn angle_for_width(groove: &str, depth: f64, asked: &GrooveAsked, width: f64) -> Result<f64> {
    let at = |angle: f64| groove_dims(groove, depth, &GrooveAsked { angle: Some(angle), ..*asked }).map(|d| d.width);
    if groove_dims(groove, depth, asked)?.angle.is_none() {
        return Err(FloatRefusal::Invalid("this groove has no angle: its gap or its rounds set its width"));
    }
    let p = preparation(groove, depth, asked)?;
    // up to flanks a hair under 90 degrees from square; a groove opens wider with every degree
    let widest = if p.both == Some(true) && p.radius.is_none() { 178.0 } else { 89.0 };
    let (mut low, mut high) = (1e-3, widest);
    if !(width.is_finite() && at(low)? <= width && width <= at(high)?) {
        return Err(FloatRefusal::Invalid("no angle opens this groove so wide: it is at least its gap and radius wide"));
    }
    for _ in 0..60 {
        let middle = (low + high) / 2.0;
        if at(middle)? < width {
            low = middle;
        } else {
            high = middle;
        }
    }
    Ok((low + high) / 2.0)
}

/// The preparation of `groove` in plates `depth` thick, as `asked` where it says and ISO 9692-1's
/// where not (the table at [`groove_sections`]), checked.
fn preparation(groove: &str, depth: f64, asked: &GrooveAsked) -> Result<Preparation> {
    let prep = |flank: f64, gap: f64, root_face: f64, radius: Option<f64>, both: Option<bool>, double: bool| Preparation {
        flank,
        gap,
        root_face,
        radius,
        both,
        double,
    };
    let mut p = match groove {
        "square" => prep(0.0, if depth <= 4.0 { depth } else { 7.0 }, 0.0, None, None, false),
        "v" => prep(25.0, 2.0, 1.0, None, Some(true), false),
        "y" => prep(30.0, 2.5, 3.0, None, Some(true), false),
        "u" => prep(10.0, 2.0, 1.5, Some(6.0), Some(true), false),
        "bevel" => prep(47.5, 3.0, 1.5, None, Some(false), false),
        "hy" => prep(47.5, 3.0, 3.0, None, Some(false), false),
        "j" => prep(15.0, 3.0, 1.5, Some(6.0), Some(false), false),
        "x" => prep(25.0, 2.0, 1.0, None, Some(true), true),
        "k" => prep(47.5, 2.5, 1.0, None, Some(false), true),
        "uu" => prep(10.0, 1.5, 3.0, Some(6.0), Some(true), true),
        "jj" => prep(15.0, 1.5, 2.0, Some(6.0), Some(false), true),
        _ => return Err(FloatRefusal::Invalid("an unknown groove")),
    };
    if let Some(a) = asked.angle {
        // a V's, Y's or X's α opens both plates: each flank takes half
        p.flank = if p.both == Some(true) && p.radius.is_none() { a / 2.0 } else { a };
    }
    p.gap = asked.gap.unwrap_or(p.gap);
    if p.both.is_some() {
        p.root_face = asked.root_face.unwrap_or(p.root_face);
    }
    // a groove with straight flanks has no radius to set
    p.radius = p.radius.map(|own| asked.radius.unwrap_or(own));
    if !(depth.is_finite() && depth > 0.0) || !(p.gap.is_finite() && p.gap >= 0.0) || !(0.0..90.0).contains(&p.flank) {
        return Err(FloatRefusal::Invalid("a groove needs a positive depth, a gap not negative, and flanks under 90 degrees from square"));
    }
    if !(p.root_face.is_finite() && p.root_face >= 0.0) || p.radius.is_some_and(|r| !(r.is_finite() && r > 0.0)) {
        return Err(FloatRefusal::Invalid("a groove's root face must not be negative, and its root radius must be positive"));
    }
    if p.both.is_some() && depth <= p.root_face {
        return Err(FloatRefusal::Invalid("a groove no deeper than its root face"));
    }
    if p.both.is_none() && p.gap <= 0.0 {
        return Err(FloatRefusal::Invalid("a square groove needs a gap"));
    }
    Ok(p)
}

/// A floating groove weld's sections (T79): the groove `groove` (one of
/// [`crate::weld::ALL_GROOVES`]) in plates `depth` thick, prepared as `asked` where it says. One
/// section, or two for a groove prepared from both faces, one from each. The rest is ISO
/// 9692-1:2004 Table 1's (welded from one side) or Table 2's (from both), the middle of each range
/// it gives:
///
/// | groove | ref.  | α or β              | b                  | c              | R                |
/// |--------|-------|---------------------|--------------------|----------------|------------------|
/// | square | 1.2   | -                   | ≈ t to 4, then 7 (6 to 8, 1.2.2) | -  | -                |
/// | v      | 1.3   | α 50 (40 to 60)     | 2 (≤ 4)            | 1 (≤ 2)        | -                |
/// | y      | 1.5   | α 60 (≈ 60)         | 2.5 (1 to 4)       | 3 (2 to 4)     | -                |
/// | u      | 1.8   | β 10 (8 to 12)      | 2 (≤ 4)            | 1.5 (≤ 3)      | 6 (≈ 6)          |
/// | bevel  | 1.9   | β 47.5 (35 to 60)   | 3 (2 to 4)         | 1.5 (1 to 2)   | -                |
/// | hy     | 1.9   | β 47.5              | 3                  | 3 (1.5's broad root face, 2 to 4) | - |
/// | j      | 1.11  | β 15 (10 to 20)     | 3 (2 to 4)         | 1.5 (1 to 2)   | 6 (1.8's: 1.11 draws none) |
/// | x      | 2.5.1 | α 50 (40 to 60)     | 2 (1 to 3)         | 1 (≤ 2)        | -                |
/// | k      | 2.9.1 | β 47.5 (35 to 60)   | 2.5 (1 to 4)       | 1 (≤ 2)        | -                |
/// | uu     | 2.7   | β 10 (8 to 12)      | 1.5 (≤ 3)          | 3 (≈ 3)        | 6 (≈ 6)          |
/// | jj     | 2.11  | β 15 (10 to 20)     | 1.5 (≤ 3)          | 2 (≥ 2)        | 6 (2.7's: 2.11 draws none) |
///
/// A flare groove ([`flare_section`]) lies between rounds `depth` across.
///
/// The groove opens on the sketch's plane and runs its depth up off it, as a fillet's second leg
/// does; with `flip_up` (the Weld panel's Below the sketch, FW18) the plates' top is the sketch's
/// plane and the groove hangs below it. A bevel's, half-Y's, J's, K's or double J's prepared plate
/// on the path's left (right with `flip_side`).
///
/// # Errors
/// [`FloatRefusal::Invalid`] for an unknown groove, a depth, gap or angle out of range, a square
/// groove with no gap, or a depth no deeper than the root face, or too shallow for the radius.
pub fn groove_sections(groove: &str, depth: f64, asked: &GrooveAsked, flip_side: bool, flip_up: bool) -> Result<Vec<FloatSection>> {
    // (the sections are drawn hanging below the plane, `sy` 1)
    let (sx, sy) = (if flip_side { -1.0 } else { 1.0 }, if flip_up { 1.0 } else { -1.0 });
    match groove {
        "flare_v" => return Ok(vec![flare_section(false, depth, asked.gap, sx, sy)?]),
        "flare_bevel" => return Ok(vec![flare_section(true, depth, asked.gap, sx, sy)?]),
        _ => {}
    }
    let p = preparation(groove, depth, asked)?;
    let flank = p.flank;
    // from both faces: each face's half of the plates, with half the root face
    let (half, c) = if p.double { (depth / 2.0, p.root_face / 2.0) } else { (depth, p.root_face) };
    let g = p.gap / 2.0;
    // with no gap the root faces touch: the weld stops at their top
    let bottom = if g > 0.0 { -half } else { c - half };
    let square = |x: f64| vec![Seg2::Line { a: Vec2::new(x, 0.0), b: Vec2::new(x, bottom) }];
    let prepared = || prepared_wall(g, half, c, flank.to_radians(), p.radius);
    let (left, right) = match p.both {
        None => (square(-g), square(g)),
        Some(true) => {
            let wall = prepared()?;
            (mirrored(&wall, -1.0, 1.0), wall)
        }
        Some(false) => (mirrored(&prepared()?, -1.0, 1.0), square(g)),
    };
    let mut sections = vec![placed(&left, &right, 1.0, sx, sy)];
    if p.double {
        // the other face's: the first mirrored about the plates' middle
        let under = |wall: &[Seg2]| shifted(&mirrored(wall, 1.0, -1.0), -depth);
        sections.push(placed(&under(&left), &under(&right), -1.0, sx, sy));
    }
    Ok(sections)
}

/// A flare groove's section (T350): between two rounds `depth` across (bars or tubes of that
/// diameter; flare-V) or a round on the left and a flat plate's face (flare-bevel), their tops in
/// the sketch's plane, filled flush with them. ISO 9692-1 gives no flare preparation: the rounds
/// touch unless a gap is typed. Flipped by `sx` and `sy` as [`placed`].
///
/// # Errors
/// [`FloatRefusal::Invalid`] for a depth that is not positive or a gap that is negative.
fn flare_section(bevel: bool, depth: f64, gap: Option<f64>, sx: f64, sy: f64) -> Result<FloatSection> {
    let gap = gap.unwrap_or(0.0);
    if !(depth.is_finite() && depth > 0.0) || !(gap.is_finite() && gap >= 0.0) {
        return Err(FloatRefusal::Invalid("a flare groove needs rounds of a positive diameter and a gap not negative"));
    }
    let (r, g) = (depth / 2.0, gap / 2.0);
    let half_turn = std::f64::consts::FRAC_PI_2;
    // from the round's top down to where it comes nearest the middle
    let left = vec![Seg2::Arc { center: Vec2::new(-(g + r), -r), radius: r, start: half_turn, sweep: -half_turn }];
    let right = if bevel {
        vec![Seg2::Line { a: Vec2::new(g, 0.0), b: Vec2::new(g, -r) }]
    } else {
        vec![Seg2::Arc { center: Vec2::new(g + r, -r), radius: r, start: half_turn, sweep: half_turn }]
    };
    Ok(placed(&left, &right, 1.0, sx, sy))
}

/// The groove between walls `left` and `right` (from their toes; the face along `(0, normal)`),
/// mirrored across the path by `sx` and through the sketch by `sy` (each 1 or -1). A mirror makes
/// the left wall seen from the face the right one (as a fillet's flips).
fn placed(left: &[Seg2], right: &[Seg2], normal: f64, sx: f64, sy: f64) -> FloatSection {
    let (l, r) = (mirrored(left, sx, sy), mirrored(right, sx, sy));
    let swap = (sx * sy < 0.0) != (normal < 0.0);
    let walls = if swap { [r, l] } else { [l, r] };
    FloatSection::Groove { walls, depth_normal: Some(Vec2::new(0.0, normal * sy)) }
}

/// `wall` moved `dy` along y.
fn shifted(wall: &[Seg2], dy: f64) -> Vec<Seg2> {
    moved(wall, Vec2::new(0.0, dy))
}

/// `wall` moved by `up`.
pub(crate) fn moved(wall: &[Seg2], up: Vec2) -> Vec<Seg2> {
    wall.iter()
        .map(|&seg| match seg {
            Seg2::Line { a, b } => Seg2::Line { a: a + up, b: b + up },
            Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center: center + up, radius, start, sweep },
            // (a blended face's cubics: left where they were, they tore the outline open, W590)
            other => other.map_controls(|p| p + up),
        })
        .collect()
}

/// The wall of the plate prepared on the right of a groove `depth` deep, from its toe on top to
/// the root: its flank at `flank` (radians) from square to the plates, down to a root face `c`
/// high at `g` right of the middle, through a radius `radius` there where it has one (a U's or a
/// J's, its lowest point on the root face's top edge).
fn prepared_wall(g: f64, depth: f64, c: f64, flank: f64, radius: Option<f64>) -> Result<Vec<Seg2>> {
    let land = Vec2::new(g, c - depth);
    let (sin, cos) = flank.det_sin_cos();
    let up = Vec2::new(sin, cos);
    let mut wall = match radius {
        None => vec![Seg2::Line { a: land + up * (-land.y / cos), b: land }],
        Some(r) => {
            let center = Vec2::new(g, c - depth + r);
            // where the flank leaves the radius, square to it
            let leave = center + Vec2::new(cos, -sin) * r;
            if leave.y >= 0.0 {
                return Err(FloatRefusal::Invalid("a groove too shallow for the radius at its root"));
            }
            vec![
                Seg2::Line { a: leave + up * (-leave.y / cos), b: leave },
                Seg2::Arc { center, radius: r, start: -flank, sweep: -(std::f64::consts::FRAC_PI_2 - flank) },
            ]
        }
    };
    // with no gap the root faces touch: no root face is welded
    if c > 0.0 && g > 0.0 {
        wall.push(Seg2::Line { a: land, b: Vec2::new(g, -depth) });
    }
    Ok(wall)
}

/// A floating edge weld's section (T79): a cap `width` wide over plate edges not modelled, the
/// sketch's plane their tops, melted `melt` into them; below it with `flip_up`. Its face is the
/// fill's.
///
/// # Errors
/// [`FloatRefusal::Invalid`] for a width or melt that is not finite and positive.
pub fn edge_section(width: f64, melt: f64, flip_up: bool) -> Result<FloatSection> {
    if !(width.is_finite() && width > 0.0 && melt.is_finite() && melt > 0.0) {
        return Err(FloatRefusal::Invalid("an edge weld's width and melt must be finite and positive"));
    }
    let side = |x: f64| vec![Seg2::Line { a: Vec2::new(x, 0.0), b: Vec2::new(x, -melt) }];
    Ok(placed(&side(-width / 2.0), &side(width / 2.0), 1.0, 1.0, if flip_up { -1.0 } else { 1.0 }))
}

/// How long `path` is (mm), every piece a line or an arc as [`float_weld`] takes them.
///
/// # Errors
/// As [`float_weld`]'s for a path of free curves it cannot follow.
pub fn path_length(path: &[PathSeg]) -> Result<f64> {
    let (path, _) = lines_and_arcs(path)?;
    path.iter().map(piece_length).sum()
}

/// One piece's length: a line's, or an arc's radius times its turn.
fn piece_length(piece: &PathSeg) -> Result<f64> {
    match *piece {
        PathSeg::Line { a, b } => Ok(len(b - a)),
        PathSeg::Arc { a, center, angle, .. } => Ok(len(a - center) * angle.abs()),
        PathSeg::Curve { .. } | PathSeg::Bezier(_) => Err(FloatRefusal::Invalid("a free curve left in a weld's path")),
    }
}

/// `path` as the lines and arcs [`float_weld`] follows.
///
/// # Errors
/// As [`float_weld`]'s for a path of free curves it cannot follow.
pub fn exact_path(path: &[PathSeg]) -> Result<Vec<PathSeg>> {
    Ok(lines_and_arcs(path)?.0)
}

/// `path` (lines and arcs, [`exact_path`]) as the pieces a tack joint's path has, an arc turning
/// forward about its axis.
///
/// # Errors
/// [`FloatRefusal::Invalid`] for a free curve in it.
pub(crate) fn tack_path(path: &[PathSeg]) -> Result<Vec<profiles::ProfileCurve>> {
    path.iter()
        .map(|piece| match *piece {
            PathSeg::Line { a, b } => Ok(profiles::ProfileCurve::Line { start: a.into(), end: b.into() }),
            PathSeg::Arc { a, center, axis, angle } => {
                let radius = len(a - center);
                let axis = if angle < 0.0 { -axis } else { axis };
                let reference = (a - center) * (1.0 / radius);
                Ok(profiles::ProfileCurve::Arc {
                    center: center.into(),
                    axis: axis.into(),
                    reference: reference.into(),
                    radius,
                    start: 0.0,
                    end: angle.abs(),
                })
            }
            PathSeg::Curve { .. } | PathSeg::Bezier(_) => Err(FloatRefusal::Invalid("a free curve left in a weld's path")),
        })
        .collect()
}

/// Points along `path` (lines and arcs, [`exact_path`]) close enough to draw and drag on, each with
/// how far along it is (mm): every piece's two ends, no two further apart than a 64th of the path
/// nor, on an arc, than 5 degrees.
///
/// # Errors
/// As [`station`]'s.
pub fn path_course(path: &[PathSeg]) -> Result<Vec<(f64, [f64; 3])>> {
    let total: f64 = path.iter().map(piece_length).sum::<Result<f64>>()?;
    let mut points = Vec::new();
    let mut from = 0.0;
    for piece in path {
        let length = piece_length(piece)?;
        let turn = if let PathSeg::Arc { angle, .. } = piece { angle.abs().to_degrees() / 5.0 } else { 0.0 };
        let steps = (64.0 * length / total).max(turn).ceil().clamp(1.0, 1024.0) as u32;
        // (the piece before ends where this one starts)
        for k in u32::from(!points.is_empty())..=steps {
            let along = length * f64::from(k) / f64::from(steps);
            let (p, _) = station(std::slice::from_ref(piece), along)?;
            points.push((from + along, [p.x, p.y, p.z]));
        }
        from += length;
    }
    Ok(points)
}

/// The part of `path` (lines and arcs, [`exact_path`]) from `from` to `to` mm along it. A piece
/// wholly inside comes back as it is.
///
/// # Errors
/// [`FloatRefusal::Invalid`] where nothing of the path lies between them.
pub fn sub_path(path: &[PathSeg], [from, to]: [f64; 2]) -> Result<Vec<PathSeg>> {
    let zone = profiles::zone_tolerance()?;
    let mut out = Vec::new();
    let mut at = 0.0;
    for piece in path {
        let l = piece_length(piece)?;
        let (low, high) = ((from - at).max(0.0), (to - at).min(l));
        at += l;
        // a sliver of a piece next to where the part starts or ends is left out
        if high - low <= zone {
            continue;
        }
        if low <= zone && high >= l - zone {
            out.push(*piece);
            continue;
        }
        out.push(match *piece {
            PathSeg::Line { a, b } => PathSeg::Line { a: a + (b - a) * (low / l), b: a + (b - a) * (high / l) },
            PathSeg::Arc { a, center, axis, angle } => {
                let start = affine::apply_point(&affine::rotation(center.into(), axis.into(), angle * low / l)?, a.into());
                PathSeg::Arc { a: start.into(), center, axis, angle: angle * (high - low) / l }
            }
            free => free,
        });
    }
    if out.is_empty() {
        return Err(FloatRefusal::Invalid("a length of the weld too short to build"));
    }
    Ok(out)
}

/// [`float_weld`] with its start's and its last end's shapes `ends`, as a fillet's on parts are
/// ([`End`]): tapered, a 45-degree ramp down to the path as long as the bead is high; rounded, down
/// to the path within one bead reach. An end shorter than that (half the weld, or the path's last
/// piece) is shaped within what there is. A path that closes has no ends. A fillet along a smooth
/// path of many pieces (a spline) shrinks whole toward the path over the same lengths, however short
/// the pieces, built into its one solid ([`sweep_smooth`]): no cut and no union.
///
/// # Errors
/// As [`float_weld`]'s.
pub fn float_weld_ended(path: &[PathSeg], up: [f64; 3], section: &FloatSection, options: &FillOptions, ends: [End; 2]) -> Result<FloatWeld> {
    let path = exact_path(path)?;
    let length = path_length(&path)?;
    let zone = profiles::zone_tolerance()?;
    let up_from = |s: f64| up_at(&path, up, s, true);
    let closed = len(station(&path, length)?.0 - station(&path, 0.0)?.0) <= zone;
    let (Some(first), Some(last)) = (path.first(), path.last()) else {
        return Err(FloatRefusal::Invalid("a floating weld needs a path"));
    };
    if closed || ends == [End::Square; 2] {
        return float_weld(&path, up, section, options);
    }
    let fill = fill_section(section, options)?;
    let shape = EndShape::of(section, &fill.region)?;
    if path.len() >= SMOOTH_PIECES && matches!(section, FloatSection::Fillet { .. }) {
        let smooth = |end: End| match end {
            End::Square => PathEnd::Square,
            End::Taper => PathEnd::Taper((shape.high - shape.low).min(length / 2.0)),
            _ => PathEnd::Round(shape.reach.min(length / 2.0)),
        };
        let (start, along) = station(&path, 0.0)?;
        let [t, n] = affine::orthonormal_axes(along.into(), up)?;
        let plane = Plane { origin: start, x: left_of(t.into(), n.into())?, y: n.into() };
        if let Ok(Some(weld)) = sweep_smooth(&plane, &fill.region, &path, SMOOTH_TOL, ends.map(smooth)) {
            return Ok(FloatWeld { welds: vec![weld], fill, notes: Vec::new() });
        }
    }
    let long = |end: End, piece: &PathSeg| -> Result<f64> {
        let wanted = match end {
            End::Square => 0.0,
            End::Taper => shape.high - shape.low,
            _ => shape.reach,
        };
        Ok(wanted.min(length / 2.0).min(piece_length(piece)?))
    };
    let (a, b) = (long(ends[0], first)?, long(ends[1], last)?);
    let (mut welds, mut notes) = (Vec::new(), Vec::new());
    if length - a - b > zone {
        let middle = float_weld(&sub_path(&path, [a, length - b])?, up_from(a)?, section, options)?;
        (welds, notes) = (middle.welds, middle.notes);
    }
    for (at_start, end, l) in [(true, ends[0], a), (false, ends[1], b)] {
        if l <= zone {
            continue;
        }
        let span = if at_start { [0.0, l] } else { [length - l, length] };
        let part = sub_path(&path, span)?;
        let [piece] = part[..] else { return Err(FloatRefusal::Invalid("a weld's end over a corner of its path")) };
        let tip = end_body(piece, l, up_from(span[0])?, section, options, &shape, end, at_start)?;
        // the start's end goes on the first weld, the last one's on the last (a U-turn splits it)
        let on = if at_start { welds.first_mut() } else { welds.last_mut() };
        match on {
            Some(weld) => *weld = united(&[weld.clone(), tip])?,
            None => welds.push(tip),
        }
    }
    Ok(FloatWeld { welds, fill, notes })
}

/// The prism of `region` in `frame` (its origin on the joint, `out` the way out of it in the section)
/// from `from` to `to` along the frame's normal, its ends shaped as [`float_weld_ended`] shapes them.
///
/// # Errors
/// The kernel's.
pub(crate) fn prism_ended(frame: &Plane, region: &Region2, out: Vec2, [from, to]: [f64; 2], ends: [End; 2]) -> Result<Body> {
    const NOTHING: FloatRefusal = FloatRefusal::Invalid("a weld's shaped end with nothing left of it");
    let prism = |a: f64, b: f64| extrude_planar_regions(frame, std::slice::from_ref(region), a, b);
    if ends == [End::Square; 2] {
        return Ok(prism(from, to)?);
    }
    let shape = EndShape::read(out, region)?;
    let along = frame.normal();
    let raised = frame.dir_to_world(out);
    // how much of each end is rounded, made apart from the rest
    // (an end longer than there is room for beside the other one is shaped within that room)
    let room = (to - from) / ends.iter().filter(|end| **end != End::Square).count().max(1) as f64;
    let round = ends.map(|end| if matches!(end, End::Square | End::Taper) { 0.0 } else { shape.reach.min(room) });
    let (high, ramp) = (shape.high - shape.low, (shape.high - shape.low).min(room));
    let mut pieces = Vec::new();
    if to - from - round[0] - round[1] > profiles::zone_tolerance()? {
        let mut middle = prism(from + round[0], to - round[1])?;
        for (end, tip, way) in [(ends[0], from, -1.0), (ends[1], to, 1.0)] {
            if end == End::Taper {
                let steep = along * (way * high) + raised * ramp;
                let plane = Plane::from_normal(frame.origin + along * tip + raised * shape.low, -steep).ok_or(NOTHING)?;
                middle = half_space(&middle, &plane, true)?.0.ok_or(NOTHING)?;
            }
        }
        pieces.push(middle);
    }
    for (l, tip, way) in [(round[0], from, -1.0), (round[1], to, 1.0)] {
        if l <= 0.0 {
            continue;
        }
        // (on a little past the tip, so the ellipsoid alone ends it)
        let (root, past) = (tip - way * l, tip + way * 0.1 * l);
        let p = frame.origin + along * root;
        let axis = |v: Vec3, k: f64| [v.x * k, v.y * k, v.z * k, 0.0];
        let place = [axis(along, l), axis(frame.x, shape.reach), axis(frame.y, shape.reach), [p.x, p.y, p.z, 1.0]];
        let ball = profiles::ball([0.0; 3], 1.0, Some(&place))?;
        pieces.push(boolean(&prism(root.min(past), root.max(past))?, &ball, BoolOp::Intersect)?.ok_or(NOTHING)?);
    }
    united(&pieces)
}

/// How far a section reaches, for its ends' shapes.
struct EndShape {
    /// The way out of the joint in the section's plane (unit): square to the line between a
    /// fillet's toes, square to a cap's plates.
    out: Vec2,
    /// The section's lowest and highest along `out`.
    low: f64,
    high: f64,
    /// Its farthest from the path.
    reach: f64,
}

impl EndShape {
    fn of(section: &FloatSection, region: &Region2) -> Result<Self> {
        let out = match *section {
            FloatSection::Fillet { legs: [z1, z2], angle, flip_side, flip_up } => {
                let (side, lift) = (if flip_side { -1.0 } else { 1.0 }, if flip_up { -1.0 } else { 1.0 });
                // (halfway between the legs only where they are alike: along that line the longer
                // leg's toe stands higher than the bead does, and its taper came out too long)
                let (sin, cos) = angle.det_sin_cos();
                let square = Vec2::new(side * z2 * sin, lift * (z1 - z2 * cos));
                square * (1.0 / square.x.det_hypot(square.y))
            }
            FloatSection::Groove { depth_normal, .. } => depth_normal.unwrap_or(Vec2::new(0.0, 1.0)),
        };
        Self::read(out, region)
    }

    /// [`EndShape::of`] for a section `region` whose way out of the joint is `out`.
    fn read(out: Vec2, region: &Region2) -> Result<Self> {
        // the arcs of a face read to a hundredth, added so none of it is missed
        const SAGITTA: f64 = 0.01;
        let far = region.outer.segs.iter().flat_map(|s| s.polyline(SAGITTA)).map(|p| p.x.det_hypot(p.y)).fold(0.0, f64::max);
        Ok(Self { out, low: -reach(region, Vec2::new(-out.x, -out.y))?, high: reach(region, out)?, reach: far + SAGITTA })
    }
}

/// The end of a weld along `piece` (one line or arc, `l` long, the section's `up` at its start),
/// shaped as `end`: its tip at the piece's start (`at_start`) or its end.
#[allow(clippy::too_many_arguments)]
fn end_body(
    piece: PathSeg,
    l: f64,
    up: [f64; 3],
    section: &FloatSection,
    options: &FillOptions,
    shape: &EndShape,
    end: End,
    at_start: bool,
) -> Result<Body> {
    const NOTHING: FloatRefusal = FloatRefusal::Invalid("a weld's shaped end with nothing left of it");
    // the section's axes where the path is at `s`: along it, left of it, up
    let axes = |s: f64| -> Result<(Vec3, [Vec3; 3])> {
        let (p, along) = station(&[piece], s)?;
        let [t, n] = affine::orthonormal_axes(along.into(), up_at(&[piece], up, s, false)?)?;
        let (t, n): (Vec3, Vec3) = (t.into(), n.into());
        Ok((p, [t, left_of(t, n)?, n]))
    };
    let body_along = |piece: PathSeg, up: [f64; 3]| float_weld(&[piece], up, section, options)?.welds.into_iter().next().ok_or(NOTHING);
    let (tip, root) = if at_start { (0.0, l) } else { (l, 0.0) };
    if end == End::Taper {
        let (p, [t, x, n]) = axes(tip)?;
        let outward = if at_start { -t } else { t };
        let raised = x * shape.out.x + n * shape.out.y;
        let plane = Plane::from_normal(p + raised * shape.low, -(outward + raised)).ok_or(NOTHING)?;
        return half_space(&body_along(piece, up)?, &plane, true)?.0.ok_or(NOTHING);
    }
    // rounded: within half an ellipsoid round the path that ends at its tip; the bead runs on a
    // little past the tip, so the ellipsoid alone ends it
    let on = 0.1 * l;
    let (longer, longer_up) = match piece {
        PathSeg::Line { a, b } => {
            let step = (b - a) * (on / l);
            (if at_start { PathSeg::Line { a: a - step, b } } else { PathSeg::Line { a, b: b + step } }, up)
        }
        PathSeg::Arc { a, center, axis, angle } => {
            let more = angle * (on / l);
            // begun before the piece's start, the section as it stands there
            let (a, up) = if at_start {
                let back = affine::rotation(center.into(), axis.into(), -more)?;
                let turn = affine::rotation([0.0; 3], axis.into(), -more)?;
                (affine::apply_point(&back, a.into()).into(), affine::apply_point(&turn, up))
            } else {
                (a, up)
            };
            (PathSeg::Arc { a, center, axis, angle: angle + more }, up)
        }
        free => (free, up),
    };
    let (p, [t, x, n]) = axes(root)?;
    let axis = |v: Vec3, k: f64| [v.x * k, v.y * k, v.z * k, 0.0];
    let place = [axis(t, l), axis(x, shape.reach), axis(n, shape.reach), [p.x, p.y, p.z, 1.0]];
    let ball = profiles::ball([0.0; 3], 1.0, Some(&place))?;
    boolean(&body_along(longer, longer_up)?, &ball, BoolOp::Intersect)?.ok_or(NOTHING)
}

/// What a floating weld follows in the model: its sketch curves chained, then the outline of each
/// contour picked whole; and the sketch's normal, the weld's up (Q19).
#[derive(Debug, Clone, PartialEq)]
pub struct FloatPath {
    /// Each path on its own: a weld per path.
    pub paths: Vec<Vec<PathSeg>>,
    /// The contours themselves, holes and all, on their sketch's plane: the last of `paths`, in
    /// the same order.
    pub regions: Vec<(Plane, Region2)>,
    pub up: [f64; 3],
}

/// A floating surfacing layer over the contour `region` of a sketch on `plane` (T79), its holes
/// left out: `thickness` thick on the sketch's normal side, or below it.
///
/// # Errors
/// [`FloatRefusal::Invalid`] for a thickness that is not finite and positive; the kernel's refusals.
pub fn float_region(plane: &Plane, region: &Region2, thickness: f64, below: bool) -> Result<Body> {
    if !(thickness.is_finite() && thickness > 0.0) {
        return Err(FloatRefusal::Invalid("a layer's thickness must be finite and positive"));
    }
    let base = if below { plane.offset(-thickness) } else { *plane };
    Ok(extrude_planar_regions(&base, std::slice::from_ref(region), 0.0, thickness)?)
}

/// The point `s` mm along `path` (lines and arcs end to end) and the path's direction there.
///
/// # Errors
/// [`FloatRefusal::Invalid`] for an empty path or a free curve in it.
pub fn station(path: &[PathSeg], s: f64) -> Result<(Vec3, Vec3)> {
    let mut rest = s;
    for (i, piece) in path.iter().enumerate() {
        let l = piece_length(piece)?;
        if rest <= l || i + 1 == path.len() {
            let f = if l > 0.0 { (rest / l).clamp(0.0, 1.0) } else { 0.0 };
            return match *piece {
                PathSeg::Line { a, b } => Ok((a + (b - a) * f, b - a)),
                PathSeg::Arc { a, center, axis, angle } => {
                    let at = affine::apply_point(&affine::rotation(center.into(), axis.into(), angle * f)?, a.into());
                    let start = arc_tangent(a, center, axis, angle)?;
                    let along = affine::apply_point(&affine::rotation([0.0; 3], axis.into(), angle * f)?, start.into());
                    Ok((at.into(), along.into()))
                }
                PathSeg::Curve { .. } | PathSeg::Bezier(_) => Err(FloatRefusal::Invalid("a free curve left in a weld's path")),
            };
        }
        rest -= l;
    }
    Err(FloatRefusal::Invalid("a floating weld needs a path"))
}

/// The section's up `s` mm along `path` (lines and arcs, [`exact_path`]), `up` at its start: turned
/// with each arc and at each corner as [`float_weld`] turns it, so what is built from there on stands
/// as the whole weld does. A path in the sketch's plane keeps the sketch's normal all along. At a
/// joint it is the next piece's with `ahead` (a part that starts there), else the one's that ends
/// there (as [`station`]'s direction).
///
/// # Errors
/// As [`station`]'s.
pub fn up_at(path: &[PathSeg], up: [f64; 3], s: f64, ahead: bool) -> Result<[f64; 3]> {
    let zone = profiles::zone_tolerance()?;
    let (mut up, mut rest) = (up, s);
    let mut before: Option<Vec3> = None;
    for piece in path {
        let l = piece_length(piece)?;
        let (_, start) = station(std::slice::from_ref(piece), 0.0)?;
        let start = start * (1.0 / len(start));
        if let Some(t) = before
            && len(start - t) > 1e-9
            && len(start + t) > 1e-9
        {
            let (axis, angle) = corner_turn(t, start)?;
            up = affine::apply_point(&affine::rotation([0.0; 3], axis.into(), angle)?, up);
        }
        // (a part leaves out a sliver of the piece before it, as [`sub_path`] does)
        let within = if ahead { rest < l - zone } else { rest <= l };
        if let PathSeg::Arc { axis, angle, .. } = *piece {
            let turned = if within { angle * (rest / l).clamp(0.0, 1.0) } else { angle };
            up = affine::apply_point(&affine::rotation([0.0; 3], axis.into(), turned)?, up);
        }
        if within {
            return Ok(up);
        }
        let (_, end) = station(std::slice::from_ref(piece), l)?;
        before = Some(end * (1.0 / len(end)));
        rest -= l;
    }
    Ok(up)
}

/// Floating tacks (T79): at each of `spans` along `path` (from its start, mm) a dome, the half of
/// the ellipsoid tacks on parts are ([`crate::weld_tack`]: the span's length along the path,
/// `radius` across) standing on the sketch on its `up` side.
///
/// # Errors
/// [`FloatRefusal::Invalid`] for a radius that is not finite and positive; as [`float_weld`]'s for
/// the path; the kernel's refusals otherwise.
pub fn float_tacks(path: &[PathSeg], up: [f64; 3], spans: &[[f64; 2]], radius: f64) -> Result<Vec<Body>> {
    if !(radius.is_finite() && radius > 0.0) {
        return Err(FloatRefusal::Invalid("a tack's radius must be finite and positive"));
    }
    let (path, _) = lines_and_arcs(path)?;
    let axis = |v: Vec3, k: f64| [v.x * k, v.y * k, v.z * k, 0.0];
    let _repeats = crate::weld_repeat::Repeats::start();
    let mut out = Vec::with_capacity(spans.len());
    for &[a, b] in spans {
        let middle = (a + b) / 2.0;
        let (p, along) = station(&path, middle)?;
        let [t, n] = affine::orthonormal_axes(along.into(), up_at(&path, up, middle, false)?)?;
        let (t, n): (Vec3, Vec3) = (t.into(), n.into());
        let left = left_of(t, n)?;
        let at = crate::weld_repeat::frame([t.into(), left.into(), n.into()], p.into());
        out.push(crate::weld_repeat::body("floating tack", &[b - a, radius], &at, || {
            let place = [axis(t, (b - a) / 2.0), axis(left, radius), axis(n, radius), [p.x, p.y, p.z, 1.0]];
            let ball = profiles::ball([0.0; 3], 1.0, Some(&place))?;
            let plane = Plane::from_normal(p, n).ok_or(FloatRefusal::Invalid("a sketch plane the kernel cannot make"))?;
            half_space(&ball, &plane, true)?.0.ok_or(FloatRefusal::Invalid("a tack with nothing on the sketch's side"))
        })?);
    }
    Ok(out)
}

/// A floating surfacing layer (T79): the region the closed `path` bounds, in the plane through
/// its start square to `up`, laid `thickness` thick on its `up` side.
///
/// # Errors
/// [`FloatRefusal::Invalid`] for a thickness that is not finite and positive, a path that does
/// not close or leaves its plane; as [`float_weld`]'s for the path; the kernel's otherwise.
pub fn float_layer(path: &[PathSeg], up: [f64; 3], thickness: f64) -> Result<Body> {
    if !(thickness.is_finite() && thickness > 0.0) {
        return Err(FloatRefusal::Invalid("a layer's thickness must be finite and positive"));
    }
    let (path, _) = lines_and_arcs(path)?;
    let zone = profiles::zone_tolerance()?;
    let (origin, along) = station(&path, 0.0)?;
    let [t, n] = affine::orthonormal_axes(along.into(), up)?;
    let (t, n): (Vec3, Vec3) = (t.into(), n.into());
    let plane = Plane { origin, x: t, y: left_of(t, n)? };
    let flat = |v: Vec3| -> Result<Vec2> {
        if plane.height(v).abs() > zone {
            return Err(FloatRefusal::Invalid("a surfacing layer's profile leaves the sketch's plane"));
        }
        Ok(plane.to_local(v))
    };
    let mut segs = Vec::with_capacity(path.len());
    let mut end: Option<Vec3> = None;
    for piece in &path {
        let seg = match *piece {
            PathSeg::Line { a, b } => {
                end = Some(b);
                Seg2::Line { a: flat(a)?, b: flat(b)? }
            }
            PathSeg::Arc { a, center, axis, angle } => {
                end = Some(affine::apply_point(&affine::rotation(center.into(), axis.into(), angle)?, a.into()).into());
                let (c, from) = (flat(center)?, flat(a)? - flat(center)?);
                // the arc's turn seen from the layer's side: against it, the other way
                let toward = affine::distance_along([0.0; 3], n.into(), axis.into());
                Seg2::Arc { center: c, radius: len(a - center), start: from.y.det_atan2(from.x), sweep: angle * toward.signum() }
            }
            PathSeg::Curve { .. } | PathSeg::Bezier(_) => return Err(FloatRefusal::Invalid("a free curve left in a weld's path")),
        };
        segs.push(seg);
    }
    if end.is_none_or(|e| len(e - origin) > zone) {
        return Err(FloatRefusal::Invalid("a surfacing layer needs a closed sketch profile"));
    }
    // counter-clockwise seen from the layer's side, as a region's outer loop runs
    Ok((plane, Region2 { outer: Loop2 { segs }.ccw(), holes: Vec::new() }))
}

/// `wall` with x scaled by `sx` and y by `sy` (each 1 or -1).
fn mirrored(wall: &[Seg2], sx: f64, sy: f64) -> Vec<Seg2> {
    let m = |p: Vec2| Vec2::new(sx * p.x, sy * p.y);
    wall.iter()
        .map(|&seg| match seg {
            Seg2::Line { a, b } => Seg2::Line { a: m(a), b: m(b) },
            Seg2::Arc { center, radius, start, sweep } => {
                Seg2::Arc { center: m(center), radius, start: (sy * start.det_sin()).det_atan2(sx * start.det_cos()), sweep: sweep * sx * sy }
            }
            other => other,
        })
        .collect()
}

/// `path` with every piece a line or an arc: a sketch's line or arc as itself, its spline or conic,
/// flat or 3D, as the lines and arcs proved within [`FREE_CURVE_TOL`] of it; and for each, the piece
/// of `path` it follows.
fn lines_and_arcs(path: &[PathSeg]) -> Result<(Vec<PathSeg>, Vec<usize>)> {
    let (mut out, mut from) = (Vec::new(), Vec::new());
    for (i, piece) in path.iter().enumerate() {
        let flat = piece.flat();
        let pieces: Option<Vec<PathSeg>> = match flat.as_ref().unwrap_or(piece) {
            // a sketch's line or arc comes back as itself
            PathSeg::Curve { plane, seg } => {
                seg.fit_arcs_within(FREE_CURVE_TOL, None, true).map(|fitted| fitted.iter().map(|s| PathSeg::of_sketch(plane, s)).collect())
            }
            PathSeg::Bezier(span) => cad_geom::arc_fit::fit_arcs(span, FREE_CURVE_TOL),
            line_or_arc => Some(vec![*line_or_arc]),
        };
        let pieces = pieces.ok_or(FloatRefusal::FreeCurve { piece: i })?;
        from.extend(std::iter::repeat_n(i, pieces.len()));
        out.extend(pieces);
    }
    Ok((out, from))
}

/// The bodies of `run`, pieces that carry on one another tangent, each with its section's plane: a
/// run of many, a spline's fitted arcs, as one smooth solid of few faces ([`sweep_smooth`]); else, or
/// where it cannot be swept so, its exact sweep ([`exact_bodies`]).
fn run_bodies(region: &Region2, run: &[(PathSeg, Plane)]) -> Result<Vec<Body>> {
    if run.len() >= SMOOTH_PIECES
        && let Some((_, plane)) = run.first()
    {
        let pieces: Vec<PathSeg> = run.iter().map(|(piece, _)| *piece).collect();
        if let Ok(Some(body)) = sweep_smooth(plane, region, &pieces, SMOOTH_TOL, [PathEnd::Square; 2]) {
            return Ok(vec![body]);
        }
    }
    exact_bodies(region, run)
}

/// The exact sweep of `run`: one piece extruded (a line) or turned (an arc), as exact as it is; several swept as one body
/// (the kernel's sweep along lines and arcs end to end, exact, with the section kept square to
/// the path as each piece turns it), so a spline's many fitted arcs are one body, not hundreds to
/// unite; piece by piece where the kernel does not sweep them.
fn exact_bodies(region: &Region2, run: &[(PathSeg, Plane)]) -> Result<Vec<Body>> {
    if let [_, _, ..] = run
        && let Some((_, plane)) = run.first()
    {
        let pieces: Vec<PathSeg> = run.iter().map(|(piece, _)| *piece).collect();
        if let Ok(body) = sweep(plane, region, &pieces) {
            return Ok(vec![body]);
        }
    }
    let mut out = Vec::new();
    for (piece, plane) in run {
        match *piece {
            PathSeg::Line { a, b } => out.push(extrude_planar_regions(plane, std::slice::from_ref(region), 0.0, len(b - a))?),
            PathSeg::Arc { a, center, axis, angle } => {
                // the axis lies in the section's plane (square to the tangent); a positive turn
                // moves the section toward the plane's normal, the path's direction
                let along = plane.to_local(a + axis);
                out.extend(revolve_whole(plane, std::slice::from_ref(region), plane.to_local(center), along, angle.abs())?);
            }
            PathSeg::Curve { .. } | PathSeg::Bezier(_) => return Err(FloatRefusal::Invalid("a free curve left in a weld's run")),
        }
    }
    Ok(out)
}

/// The section's region filled as `options` asks.
pub(crate) fn fill_section(section: &FloatSection, options: &FillOptions) -> Result<ChannelFill> {
    let filled = match *section {
        FloatSection::Fillet { legs: [z1, z2], angle, flip_side, flip_up } => {
            if !(z1.is_finite() && z2.is_finite() && z1 > 0.0 && z2 > 0.0) {
                return Err(FloatRefusal::Invalid("fillet legs that are not finite and positive"));
            }
            if !(angle > 0.0 && angle < std::f64::consts::PI) {
                return Err(FloatRefusal::Invalid("an angle between the legs not between 0 and 180 degrees"));
            }
            let side = if flip_side { -1.0 } else { 1.0 };
            let lift = if flip_up { -1.0 } else { 1.0 };
            let root = Vec2::ZERO;
            let toe_1 = Vec2::new(side * z1, 0.0);
            let toe_2 = Vec2::new(side * z2 * angle.det_cos(), lift * z2 * angle.det_sin());
            // the second leg's wall on the left seen from the face (as the 26 Nov probe built it);
            // one flip mirrors the section, which swaps them
            let (left, right) = (vec![Seg2::Line { a: toe_2, b: root }], vec![Seg2::Line { a: toe_1, b: root }]);
            let (left, right) = if side * lift < 0.0 { (right, left) } else { (left, right) };
            fill_channel(&left, &right, None, options)?
        }
        FloatSection::Groove { walls: [ref left, ref right], depth_normal } => fill_channel(left, right, depth_normal, options)?,
    };
    filled.map_err(|refusal| FloatRefusal::Fill { why: refusal.why, fit: refusal.fit })
}

/// What happens to the frame at a joint.
enum Corner {
    /// The pieces run on in one direction.
    Straight,
    /// The path doubles back.
    UTurn,
    /// The frame turned: its new `up`, the bodies that close the outside of the bend, and the
    /// angle where the turn left the section's plane.
    Turned { up: Vec3, fill: Vec<Body>, out_of_plane: Option<f64> },
}

/// The corner at `at` from direction `t` (unit, with unit `up` square to it) to `next` (unit):
/// the frame turned about the line square to both, and the part of `region` that the turn moves
/// forward turned with it.
fn corner(region: &Region2, at: Vec3, t: Vec3, up: Vec3, next: Vec3, zone: f64) -> Result<Corner> {
    // directions within rounding of each other, or of each other's opposite
    if len(next - t) <= 1e-9 {
        return Ok(Corner::Straight);
    }
    if len(next + t) <= 1e-9 {
        return Ok(Corner::UTurn);
    }
    let (axis, angle) = corner_turn(t, next)?;
    let turned_up: Vec3 = affine::apply_point(&affine::rotation([0.0; 3], axis.into(), angle)?, up.into()).into();
    let plane = Plane { origin: at, x: left_of(t, up)?, y: up };
    // in the section's plane: the axis through the root, and the side the turn moves forward
    let a = plane.to_local(at + axis);
    let forward = Vec2::new(-a.y, a.x);
    // the half-plane must hold the whole section: its reach both ways along the axis and across it
    let mut most = 0.0_f64;
    for u in [a, Vec2::new(-a.x, -a.y), forward, Vec2::new(-forward.x, -forward.y)] {
        most = most.max(reach(region, u)?.abs());
    }
    // a turn that moves no point of the section by more than the zone tolerance (each lies within
    // twice `most` of the root) needs no fill, and the kernel turns nothing that little: the pieces
    // of a spline's fit that are not quite tangent, or two sketch lines a hair off one line
    if 2.0 * most * angle.abs() <= zone {
        return Ok(Corner::Straight);
    }
    let far = 10.0 * most + 10.0;
    let half = Region2 {
        outer: Loop2::polygon(&[
            Vec2::new(-far * a.x, -far * a.y),
            Vec2::new(far * a.x, far * a.y),
            Vec2::new(far * (a.x + forward.x), far * (a.y + forward.y)),
            Vec2::new(far * (forward.x - a.x), far * (forward.y - a.y)),
        ]),
        holes: Vec::new(),
    };
    let ahead = planar_regions_boolean(std::slice::from_ref(region), &[half], BoolOp::Intersect, zone.clamp(1e-9, 1.0))?;
    let mut fill = Vec::new();
    for part in &ahead {
        fill.extend(revolve_whole(&plane, std::slice::from_ref(part), Vec2::ZERO, a, angle)?);
    }
    let in_plane = len(axis - up) <= 1e-9 || len(axis + up) <= 1e-9;
    Ok(Corner::Turned { up: turned_up, fill, out_of_plane: (!in_plane).then_some(angle) })
}

/// The turn from direction `t` to `next` (both unit, neither along the other): its axis, square to
/// both, and its angle.
fn corner_turn(t: Vec3, next: Vec3) -> Result<(Vec3, f64)> {
    // frame_axes(t, next) gives x = y × t with y along next's part square to t: x runs along
    // next × t, so the turn's axis (along t × next) is -x
    let [x, _] = affine::frame_axes(t.into(), next.into())?;
    let axis = -Vec3::from(x);
    Ok((axis, affine::signed_unit_angle(axis.into(), t.into(), next.into())?))
}

/// The direction an arc from `a` about `axis` through `center` runs at `a`, for a turn of `angle`.
fn arc_tangent(a: Vec3, center: Vec3, axis: Vec3, angle: f64) -> Result<Vec3> {
    if !(angle.is_finite() && angle != 0.0) {
        return Err(FloatRefusal::Invalid("an arc that turns by no angle"));
    }
    // frame_axes(axis, a - center) gives x = unit(a - center) × unit(axis): along -(axis × radius),
    // the direction of a positive turn
    let [x, _] = affine::frame_axes(axis.into(), (a - center).into())?;
    let x = Vec3::from(x);
    Ok(if angle > 0.0 { -x } else { x })
}

/// The unit `x` of a section's frame: `up × t`, left of `t` seen from `up`'s tip.
fn left_of(t: Vec3, up: Vec3) -> Result<Vec3> {
    // frame_axes(t, up) gives y = up (square to t) and x = y × t
    let [x, _] = affine::frame_axes(t.into(), up.into())?;
    Ok(x.into())
}

/// How far `region` reaches along the unit 2D direction `u`: an arc's farthest point is its
/// circle's where the arc passes `u`'s direction, else one of its ends (its whole circle would
/// overstate a convex fillet face's flat arc several times over: FP09, a 5 read as reaching 17.95,
/// refused on bends it fits and its tapered ends cut back 20 mm).
fn reach(region: &Region2, u: Vec2) -> Result<f64> {
    let along = |p: Vec2| p.x * u.x + p.y * u.y;
    let tau = std::f64::consts::TAU;
    let mut most = f64::NEG_INFINITY;
    for seg in region.loops().flat_map(|l| &l.segs) {
        most = most.max(match *seg {
            Seg2::Line { a, b } => along(a).max(along(b)),
            Seg2::Arc { center, radius, start, sweep } => {
                let from = if sweep < 0.0 { start + sweep } else { start };
                if sweep.abs() >= tau || (u.y.det_atan2(u.x) - from).rem_euclid(tau) <= sweep.abs() {
                    along(center) + radius
                } else {
                    let end = |angle: f64| {
                        let (sin, cos) = angle.det_sin_cos();
                        along(center + Vec2::new(cos, sin) * radius)
                    };
                    end(start).max(end(start + sweep))
                }
            }
            _ => return Err(FloatRefusal::Invalid("a section bounded by curves other than lines and arcs")),
        });
    }
    Ok(most)
}

/// The bodies as one.
fn united(bodies: &[Body]) -> Result<Body> {
    match bodies {
        [] => Err(FloatRefusal::Invalid("a weld with no body")),
        [one] => Ok(one.clone()),
        _ => Ok(union_all(&bodies.iter().collect::<Vec<_>>())?),
    }
}

fn len(v: Vec3) -> f64 {
    v.len()
}

#[cfg(test)]
#[path = "weld_float_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
