//! Frame geometry on the record's values (`crate::frame_data`): frame-stock paths, member
//! trims and gusset plates. A piece, member or support comes in as its data and is checked
//! again from it (`from_data`) before it is used.

use cad_values::{Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::KernelError;

use crate::frame_data::{Axis, Cut, Dimensions, End, Extent, MemberData, PieceData, Placement, Prepared, SupportData, SupportFrames};
use crate::frames_api::{GussetFailure, JointPlateFailure, MemberRefusal, PathFailure, PathRefusal, RunOn, TrimRefusal, TrimTarget};
use crate::joint_plate_data as jp;
use crate::ops::{frame_gusset as gusset, frame_joint_plate as joint_plate, frame_member as stock, frame_trim as trim};

/// The most a stock member may lean from vertical and still have its section follow world up.
pub const FRAME_VERTICAL_TOLERANCE: f64 = stock::VERTICAL_TOLERANCE;

/// The farthest (mm) a member's end may move from its line's start.
pub const FRAME_MAX_REACH: f64 = trim::MAX_REACH;

/// Most members one joint plate's joint takes.
pub const FRAME_JOINT_PLATE_MAX_MEMBERS: usize = joint_plate::MAX_MEMBERS;

/// The farthest (mm) a joint plate's corner may be from the joint.
pub const FRAME_JOINT_PLATE_MAX_REACH: f64 = joint_plate::MAX_REACH;

/// Most holes one member of a joint plate may be fitted with.
pub const FRAME_JOINT_PLATE_MAX_HOLES_PER_RUN: usize = joint_plate::MAX_HOLES_PER_RUN;

/// Most points one joint plate weld run has.
pub const FRAME_JOINT_PLATE_MAX_RUN_POINTS: usize = joint_plate::MAX_RUN_POINTS;

/// Most segments one joint plate's outline has, so most weld runs one plate gives.
pub const FRAME_JOINT_PLATE_MAX_OUTLINE_SEGMENTS: usize = joint_plate::MAX_OUTLINE_SEGMENTS;

/// A stock path's refusal, its kind and its words.
fn refused(why: PathRefusal) -> PathFailure {
    PathFailure::Refused { why, words: why.to_string() }
}

/// `f` run as the kernel call `frame_member`, as the kernel's own calls are guarded: a refusal is
/// that call's failure (its failure code names `FrameMember`), and a panic in `f` its error.
fn guarded<T>(f: impl FnOnce() -> Result<T, PathFailure>) -> Result<T, PathFailure> {
    solidcraft_kernel::runtime::guarded_refusable("frame_member", "FrameMember", f).map_err(|e| PathFailure::Failed(e.to_string()))?
}

fn piece(data: &PieceData) -> Result<stock::Piece, PathFailure> {
    stock::Piece::from_data(data).map_err(refused)
}

fn pieces(path: &[PieceData]) -> Result<Vec<stock::Piece>, PathFailure> {
    path.iter().map(piece).collect()
}

fn made(p: Result<stock::Piece, PathRefusal>) -> Result<PieceData, PathFailure> {
    p.map(|p| p.data()).map_err(refused)
}

fn member(data: &MemberData) -> Result<trim::Member, MemberRefusal> {
    trim::Member::from_data(data)
}

/// One finite straight piece of stock from `a` to `b`.
pub fn stock_line(a: Vec3, b: Vec3) -> Result<PieceData, PathFailure> {
    guarded(|| made(stock::line(a, b)))
}

/// One open spatial arc from `a` to `b` on the circle of `center`, unit `normal` and `radius`.
pub fn stock_spatial_arc(a: Vec3, b: Vec3, center: Vec3, normal: Vec3, radius: f64) -> Result<PieceData, PathFailure> {
    guarded(|| made(stock::spatial_arc(a, b, center, normal, radius)))
}

/// A sketch line or arc on `plane`, placed in world coordinates.
pub fn stock_planar(plane: &Plane, segment: &Seg2) -> Result<PieceData, PathFailure> {
    guarded(|| made(stock::planar(plane, segment)))
}

/// The line from `start` to `end` over its parameter `interval`.
pub fn stock_retained_line(start: Vec3, end: Vec3, interval: [f64; 2]) -> Result<PieceData, PathFailure> {
    guarded(|| made(stock::retained_line(start, end, interval)))
}

/// The length of `piece` when it is a line; `None` for a bend.
pub fn stock_line_length(piece_data: &PieceData) -> Result<Option<f64>, PathFailure> {
    guarded(|| Ok(piece(piece_data)?.line_length()))
}

/// `pieces` turned as needed to run along one open tangent chain in the order given; unchanged
/// on a refusal.
pub fn orient_stock(path: &mut [PieceData]) -> Result<(), PathFailure> {
    guarded(|| {
        let mut oriented = pieces(path)?;
        stock::orient(&mut oriented).map_err(refused)?;
        for (d, p) in path.iter_mut().zip(oriented) {
            *d = p.data();
        }
        Ok(())
    })
}

/// A section's axes for a member along `direction`, y as near world up as it can be, turned by
/// `turn` about the path.
pub fn member_axes(direction: Vec3, turn: f64) -> Result<Option<(Vec3, Vec3)>, PathFailure> {
    guarded(|| Ok(stock::member_axes(direction, turn)))
}

/// The section plane at the start of `first`, anchored at `at` and turned by `turn`.
pub fn stock_section_plane(first: &PieceData, at: Vec2, turn: f64) -> Result<Plane, PathFailure> {
    guarded(|| stock::section_plane(&piece(first)?, at, turn).map_err(refused))
}

/// The section planes at both ends of `path`, using the sweep's transported frame.
pub fn stock_terminal_planes(path: &[PieceData], at: Vec2, turn: f64) -> Result<[Plane; 2], PathFailure> {
    guarded(|| stock::terminal_planes(&pieces(path)?, at, turn).map_err(refused))
}

/// Whether `region`, anchored at `at` and turned by `turn`, clears every bend of `path`.
pub fn check_bend_clearance(path: &[PieceData], region: &Region2, at: Vec2, turn: f64) -> Result<(), PathFailure> {
    guarded(|| stock::check_bend_clearance(&pieces(path)?, region, at, turn).map_err(refused))
}

/// The member along the line from `start` to `end`, its section in `section` with the box
/// `lo`..`hi`.
pub fn member_along(section: &Plane, start: Vec3, end: Vec3, lo: Vec2, hi: Vec2) -> Result<MemberData, MemberRefusal> {
    trim::Member::along(section, start, end, lo, hi).map(|m| m.data())
}

/// The middle line of `member` and where its `ends` cross it.
pub fn member_axis(m: &MemberData, ends: &[Option<Plane>; 2]) -> Result<Axis, MemberRefusal> {
    trim::axis(&member(m)?, ends)
}

/// The range `member`'s section is extruded over for its `ends`, and which ends are cut at a
/// slant.
pub fn member_extent(m: &MemberData, ends: &[Option<Plane>; 2]) -> Result<Extent, MemberRefusal> {
    trim::extent(&member(m)?, ends)
}

/// Where the ends of `member` are cut after trimming it to `targets`.
pub fn trim_member(
    m: &MemberData,
    ends: &[Option<Plane>; 2],
    end: End,
    targets: &[TrimTarget<'_>],
    gap: f64,
) -> Result<[Option<Cut>; 2], TrimRefusal> {
    trim_member_indexed(m, ends, end, targets, gap).map(|hits| hits.map(|hit| hit.map(|(_, cut)| cut)))
}

/// Like [`trim_member`], retaining the index of each target used.
pub fn trim_member_indexed(
    m: &MemberData,
    ends: &[Option<Plane>; 2],
    end: End,
    targets: &[TrimTarget<'_>],
    gap: f64,
) -> Result<[Option<(usize, Cut)>; 2], TrimRefusal> {
    let refused = |target: Option<usize>| move |why| TrimRefusal::Member { target, why };
    let trimmed = member(m).map_err(refused(None))?;
    // The target members checked first, each refusal naming its target as the trim's would.
    let mut members = Vec::with_capacity(targets.len());
    for (k, t) in targets.iter().enumerate() {
        members.push(match t {
            TrimTarget::Member { member: data, .. } => Some(member(data).map_err(refused(Some(k)))?),
            TrimTarget::Plane(_) | TrimTarget::Point(_) | TrimTarget::Line { .. } => None,
        });
    }
    let mut checked = Vec::with_capacity(targets.len());
    for (k, (t, m)) in targets.iter().zip(&members).enumerate() {
        checked.push(match (t, m) {
            (TrimTarget::Member { ends, side, .. }, Some(member)) => trim::Target::Member { member, ends, side: *side },
            (TrimTarget::Plane(plane), _) => trim::Target::Plane(plane),
            (TrimTarget::Point(at), _) => trim::Target::Point(*at),
            (TrimTarget::Line { at, along }, _) => trim::Target::Line { at: *at, along: *along },
            // Every member target was checked above, in order.
            (TrimTarget::Member { .. }, None) => return Err(refused(Some(k))(MemberRefusal::Degenerate)),
        });
    }
    trim::trim_indexed(&trimmed, ends, end, &checked, gap)
}

/// The end of `member` run on past a body whose box runs `lo` to `hi`, to be coped to it.
pub fn member_run_on(m: &MemberData, ends: &[Option<Plane>; 2], end: End, lo: Vec3, hi: Vec3, inside: Vec2) -> Result<RunOn, MemberRefusal> {
    trim::run_on(&member(m)?, ends, end, lo, hi, inside)
}

/// How far to move copies of a coping target to stand `gap` off its flat faces.
pub fn cope_gap_moves(normals: &[[f64; 3]], gap: f64) -> Vec<[f64; 3]> {
    trim::gap_moves(normals, gap)
}

/// The plane a gusset support's faces share.
pub fn gusset_support_plane(first: Option<&Plane>, candidate: &Plane, size: f64, tolerance: f64) -> Result<Plane, GussetFailure<KernelError>> {
    gusset::support_plane(first, candidate, size, tolerance)
}

/// A gusset support's material from its faces' trimmed loops.
pub fn gusset_support(frames: &SupportFrames, faces: &[Vec<Vec<Seg2>>]) -> Result<SupportData, GussetFailure<KernelError>> {
    gusset::support(frames, faces).map(|s| s.data())
}

/// The gusset plate between `supports`.
pub fn gusset_prepare([a, b]: [&SupportData; 2], dimensions: Dimensions, placement: Placement) -> Result<Prepared, GussetFailure<KernelError>> {
    let a = gusset::Support::from_data(a)?;
    let b = gusset::Support::from_data(b)?;
    gusset::prepare([&a, &b], dimensions, placement)
}

/// `wanted` with each leg and the thickness made no larger than fits on `supports`; `None` when
/// smaller ones don't help.
///
/// # Errors
/// A support that isn't one.
pub fn gusset_largest_sizes(
    [a, b]: [&SupportData; 2],
    wanted: Dimensions,
    placement: Placement,
) -> Result<Option<Dimensions>, GussetFailure<KernelError>> {
    let a = gusset::Support::from_data(a)?;
    let b = gusset::Support::from_data(b)?;
    Ok(gusset::largest_sizes([&a, &b], wanted, placement))
}

/// A saved support pick `at` put back on `plane`.
pub fn gusset_support_pick(plane: &Plane, at: Vec3) -> Vec3 {
    gusset::support_pick(plane, at)
}

/// The refusals of a joint whose lines don't meet ([`JointPlateFailure::Unmet`]).
const UNMET: [&str; 2] = [crate::joint_plate::NO_MEETING, crate::joint_plate::NO_REACH];

/// The layout's refusal of a member whose body isn't square to the plate in its line's frame
/// (as when the body was moved off its line after it was made).
pub const JOINT_PLATE_OFF_SQUARE: &str = crate::joint_plate::OFF_SQUARE;

/// A joint plate's joint: J, the plate's frame and each member line's axes there, from the
/// picked `face` (its plane, its normal out of the member) and the members' `lines`.
pub fn joint_plate_joint(face: &Plane, lines: &[(Vec3, Vec3)]) -> Result<jp::Joint, JointPlateFailure<KernelError>> {
    joint_plate::joint(face, lines).map(|j| j.data()).map_err(|e| match e {
        JointPlateFailure::Refused(reason) if UNMET.contains(&reason.as_str()) => JointPlateFailure::Unmet(reason),
        e => e,
    })
}

/// Every joint in the picked `face`'s plane, as ascending indices into `lines`: those within
/// `band` below the face, nearest `near` first.
pub fn joint_plate_find_joints(
    face: &Plane,
    lines: &[(Vec3, Vec3)],
    band: f64,
    near: Vec3,
) -> Result<Vec<Vec<usize>>, JointPlateFailure<KernelError>> {
    joint_plate::find_joints(face, lines, band, near)
}

/// The plates and packers at `joint` for its members' bodies `measured` (one per line, in
/// line order), laid out by `settings`.
pub fn joint_plate_layout(
    joint: &jp::Joint,
    measured: &[jp::Measured],
    settings: &jp::Settings,
) -> Result<jp::Layout, JointPlateFailure<KernelError>> {
    let joint = joint_plate::Joint::from_data(joint);
    let settings = joint_plate::Settings::from_data(settings);
    joint_plate::layout(&joint, measured, &settings).map(joint_plate::Layout::data)
}

/// A point on the bore of `radius` that `cut` drills, half way through `depth` along its axis.
pub fn joint_plate_bore_point(cut: &jp::HoleCut, radius: f64, depth: (f64, f64)) -> Result<Vec3, JointPlateFailure<KernelError>> {
    joint_plate::bore_point(cut, radius, depth)
}

/// The distance between neighbouring holes of two staggered hole lines `gauge` apart at `pitch`.
pub fn joint_plate_stagger_pair(gauge: f64, pitch: f64) -> f64 {
    joint_plate::stagger_pair(gauge, pitch)
}

/// The gauge of two staggered hole lines whose neighbouring holes at `pitch` are `pair` apart.
pub fn joint_plate_stagger_gauge(pair: f64, pitch: f64) -> f64 {
    joint_plate::stagger_gauge(pair, pitch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::{frame_member as stock, frame_trim as trim};

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    #[test]
    fn routed_stock_paths_are_solidcores() {
        assert_eq!(FRAME_VERTICAL_TOLERANCE, stock::VERTICAL_TOLERANCE);
        assert_eq!(FRAME_MAX_REACH, trim::MAX_REACH);
        let line = stock_line(v(100.0, -200.0, 0.0), v(100.0, 0.0, 0.0)).unwrap();
        assert_eq!(line, stock::line(v(100.0, -200.0, 0.0), v(100.0, 0.0, 0.0)).unwrap().data());
        let arc = stock_spatial_arc(v(100.0, 0.0, 0.0), v(0.0, 100.0, 0.0), Vec3::ZERO, v(0.0, 0.0, 1.0), 100.0).unwrap();
        assert_eq!(stock_line_length(&line).unwrap(), Some(200.0));
        assert_eq!(stock_line_length(&arc).unwrap(), None);
        // picked back to front: both turned, as ops turns them
        let mut path = [arc, line];
        orient_stock(&mut path).unwrap();
        let mut direct = [stock::Piece::from_data(&arc).unwrap(), stock::Piece::from_data(&line).unwrap()];
        stock::orient(&mut direct).unwrap();
        assert_eq!(path, direct.map(|p| p.data()));
        let plane = stock_section_plane(&path[0], Vec2::new(3.0, 7.0), 0.5).unwrap();
        assert_eq!(plane, stock::section_plane(&direct[0], Vec2::new(3.0, 7.0), 0.5).unwrap());
        // a refusal keeps its kind and the kernel's words
        let refused = stock_line(Vec3::ZERO, Vec3::ZERO).unwrap_err();
        let words = stock::line(Vec3::ZERO, Vec3::ZERO).unwrap_err().to_string();
        assert_eq!(refused, PathFailure::Refused { why: PathRefusal::Line, words: words.clone() });
        assert_eq!(refused.to_string(), words);
        let mut gap = [line, stock_line(v(100.0, 10.0, 0.0), v(100.0, 20.0, 0.0)).unwrap()];
        let before = gap;
        let PathFailure::Refused { why, .. } = orient_stock(&mut gap).unwrap_err() else { panic!("a refusal") };
        assert_eq!(why, PathRefusal::Connection(1));
        assert_eq!(gap, before, "a refused traversal leaves its input unchanged");
    }

    #[test]
    fn joints_that_dont_meet_are_unmet_with_their_reason() {
        let face = Plane { origin: Vec3::ZERO, x: v(1.0, 0.0, 0.0), y: v(0.0, 1.0, 0.0) };
        // Parallel lines 20 apart meet nowhere; a branch on the chord's line ending 100 short of
        // the other branch's start doesn't reach J.
        let apart = [(v(-500.0, 0.0, 0.0), v(500.0, 0.0, 0.0)), (v(-500.0, 20.0, 0.0), v(500.0, 20.0, 0.0))];
        let short = [(v(-500.0, 0.0, 0.0), v(500.0, 0.0, 0.0)), (v(0.0, 0.0, 0.0), v(0.0, 300.0, 0.0)), (v(100.0, 100.0, 0.0), v(300.0, 300.0, 0.0))];
        for (lines, why) in [(&apart[..], crate::joint_plate::NO_MEETING), (&short[..], crate::joint_plate::NO_REACH)] {
            assert_eq!(joint_plate_joint(&face, lines).unwrap_err(), JointPlateFailure::Unmet(why.to_string()));
        }
    }

    #[test]
    fn flat_cuts_identify_used_targets_across_misses_in_either_order() {
        let rail = member_along(&Plane::YZ, Vec3::ZERO, v(100.0, 0.0, 0.0), Vec2::new(-5.0, -5.0), Vec2::new(5.0, 5.0)).unwrap();
        let along = TrimTarget::Plane(&Plane::XY);
        let start = TrimTarget::Point(v(-40.0, 0.0, 0.0));
        let end = TrimTarget::Point(v(150.0, 0.0, 0.0));
        for (targets, indices) in [([end, along, start], [2, 0]), ([start, end, along], [0, 1])] {
            let hits = trim_member_indexed(&rail, &[None, None], End::Nearer, &targets, 2.0).unwrap();
            assert_eq!(hits.map(|h| h.unwrap().0), indices);
            assert_eq!(hits.map(|h| h.unwrap().1.origin.x), [-38.0, 148.0]);
        }
    }

    #[test]
    fn routed_member_trims_are_solidcores() {
        let section = Plane { origin: v(100.0, 0.0, 0.0), x: v(0.0, 1.0, 0.0), y: v(0.0, 0.0, 1.0) };
        let (lo, hi) = (Vec2::new(-22.5, -22.5), Vec2::new(22.5, 22.5));
        let rail = member_along(&section, v(100.0, 0.0, 0.0), v(300.0, 0.0, 0.0), lo, hi).unwrap();
        let direct = trim::Member::along(&section, v(100.0, 0.0, 0.0), v(300.0, 0.0, 0.0), lo, hi).unwrap();
        assert_eq!(rail, direct.data());
        let across = Plane { origin: v(250.0, 0.0, 0.0), x: v(0.0, 1.0, 0.0), y: v(0.0, 0.0, 1.0) };
        let none = [None, None];
        let cuts = trim_member(&rail, &none, End::Nearer, &[TrimTarget::Plane(&across)], 0.0).unwrap();
        assert_eq!(cuts, trim::trim(&direct, &none, End::Nearer, &[trim::Target::Plane(&across)], 0.0).unwrap());
        let ends = [None, Some(across)];
        assert_eq!(member_axis(&rail, &ends).unwrap(), trim::axis(&direct, &ends).unwrap());
        assert_eq!(member_extent(&rail, &ends).unwrap(), trim::extent(&direct, &ends).unwrap());
        let along = Plane { origin: v(250.0, 0.0, 0.0), x: v(1.0, 0.0, 0.0), y: v(0.0, 0.0, 1.0) };
        assert_eq!(member_axis(&rail, &[None, Some(along)]), Err(MemberRefusal::RunsAlong));
        assert_eq!(trim_member(&rail, &none, End::Nearer, &[TrimTarget::Plane(&along)], 0.0), Err(TrimRefusal::MeetsNone));
    }
}
