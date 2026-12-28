//! Grooves that change evenly along the joint (W25): plates cut at a slant along their edges, plates that
//! taper in thickness, any number of drifting flat faces at once (Q217, Q269), and bevels whose angle
//! changes, faces that twist between two straight edges ([`twists`]). The joint then runs square to
//! the plates' ends ([`cut`]), and the weld lies on the walls as they are from end to end ([`body`], Q223).

use cad_geom::affine::{PARALLEL_ANGLE, directions_parallel};
use cad_geom::vector::{direction_between, dot};
use cad_values::{Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{Body, FillOptions, affine, union_all};

use super::{
    ALLOWANCE, DRIFT_SLOPE, End, GroovePick, GrooveRefusal, Joint, JointPart, Piece, Result, cut_along, ends, fill_from_root, lerp, level_ends, near,
    on_face, picked, piece_walls, point, same, span, straight, toe_edge,
};
use crate::weld_contact::loft_pinned;
use crate::weld_tolerance::{ACCURACY, butt_gap_past};

/// How often a stretch is halved where its corners do not run straight from end to end: the bead's own depth
/// on a wall that twists, a root gap that closes at one end.
const HALVINGS: u8 = 3;

/// The two walls of a groove in the joint's frame, the left one first.
type Walls = [Vec<Seg2>; 2];

/// The joint between the two picks cut along the direction its faces run straight along ([`cut_along`]); but
/// where one of them drifts, or there is no such direction, square to the plates' ends, if as much of the
/// joint keeps its section so. (Along the one wall that drifts the plates' ends lie askew.)
///
/// # Errors
/// As [`cut_along`]'s.
pub(super) fn cut(picks: [&GroovePick<'_>; 2], parts: [JointPart; 2], through: bool, zone: f64) -> Result<Joint> {
    let first = cut_along(picks, parts, through, zone, None);
    let changes = match &first {
        Ok(joint) => joint.drift.is_some(),
        Err(refused) => matches!(
            refused,
            GrooveRefusal::DirectionUndetermined
                | GrooveRefusal::DirectionUndecided
                | GrooveRefusal::GrooveFaceNotStraight { .. }
                | GrooveRefusal::GrooveFaceNotProved { .. }
                | GrooveRefusal::GrooveFaceNeverWhole { .. }
        ),
    };
    if !changes {
        return first;
    }
    let Ok(Some(d)) = square_to_ends(picks, parts, through, zone) else { return first };
    let Ok(square) = cut_along(picks, parts, through, zone, Some(d)) else { return first };
    let kept = |joint: &Joint| joint.stretches.iter().map(|(s, _)| s.to - s.from).sum::<f64>();
    let as_much = match &first {
        Ok(first) => kept(&square) > kept(first) - zone,
        Err(_) => kept(&square) > zone,
    };
    if as_much { Ok(square) } else { first }
}

/// The direction square to the plates' ends at the joint: the flat faces beside both a plate's outer face and
/// its groove faces, the way most of them look. `None` where none lies across the joint, or where a face of
/// the joint is neither straight along that direction nor a flat one that drifts a little ([`slopes`]).
fn square_to_ends(picks: [&GroovePick<'_>; 2], parts: [JointPart; 2], through: bool, zone: f64) -> Result<Option<[f64; 3]>> {
    let mut ways: Vec<[f64; 3]> = Vec::new();
    let mut faces: Vec<(&GroovePick<'_>, usize)> = Vec::new();
    for ((pick, part), on_through) in picks.into_iter().zip(parts).zip([false, through]) {
        faces.push((pick, pick.outer));
        if on_through {
            continue;
        }
        let groove = picked(pick, part)?;
        faces.extend(groove.iter().map(|&f| (pick, f)));
        let topology = pick.part.topology();
        let Some([a, b]) = toe_edge(pick, &groove)?.and_then(|toe| topology.edge_vertices(toe)) else { return Ok(None) };
        let (Some(a), Some(b)) = (pick.part.vertex_point(a as usize), pick.part.vertex_point(b as usize)) else { return Ok(None) };
        let Some(toe) = direction_between(point(a), point(b)) else { return Ok(None) };
        let beside = |of: &[usize]| -> Result<Vec<usize>> {
            let mut beside: Vec<usize> = pick.part.rim_edges(of)?.into_iter().flat_map(|e| topology.edge_faces(e)).collect();
            beside.sort_unstable();
            beside.dedup();
            Ok(beside)
        };
        let walls = beside(&groove)?;
        for f in beside(&[pick.outer])?.into_iter().filter(|f| walls.contains(f) && *f != pick.outer && !groove.contains(f)) {
            ways.extend(pick.part.face_plane_normal(f)?.map(|n| n.value).filter(|&n| directions_parallel(toe, n, DRIFT_SLOPE)));
        }
    }
    let alike = |d: [f64; 3]| ways.iter().filter(|&&way| directions_parallel(d, way, PARALLEL_ANGLE)).count();
    // (of as many each way the first, the left plate's)
    let Some(&d) = ways.iter().rev().max_by_key(|way| alike(**way)) else { return Ok(None) };
    for (pick, f) in faces {
        if !straight(pick, f, d, zone)? && !slopes(pick, f, d)? && (f == pick.outer || !twists(pick.part, f)?) {
            return Ok(None);
        }
    }
    Ok(Some(d))
}

/// Three places between two ends: where a face or an edge is held against the straight lines it is taken for.
const BETWEEN: [f64; 3] = [0.25, 0.5, 0.75];

/// Whether face `f` of `part` twists between straight edges: not flat, and four edges each of them straight,
/// as a bevel cut at one angle at a plate's one end and at another at its other end is.
///
/// # Errors
/// The kernel's.
pub(crate) fn twists(part: &Body, f: usize) -> Result<bool> {
    if part.face_plane_normal(f)?.is_some() {
        return Ok(false);
    }
    let edges = part.rim_edges(&[f])?;
    if edges.len() != 4 {
        return Ok(false);
    }
    let tol = super::zone_tolerance()? * ALLOWANCE;
    for e in edges {
        let Some([a, b]) = part.topology().edge_vertices(e) else { return Ok(false) };
        let (Some(a), Some(b)) = (part.vertex_point(a as usize), part.vertex_point(b as usize)) else { return Ok(false) };
        for k in BETWEEN {
            let on_line = affine::parallelogram_point([0.0; 3], point(a), point(b), 1.0 - k, k);
            if !part.closest_to_point(&[], &[e], on_line)?.is_some_and(|c| c.distance <= tol) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Whether the face `face` that twists between the two `runs` of its edges along the joint lies, across the
/// joint, on the straight line from the one to the other: held at three places along `span` and three across.
pub(super) fn lies_between(pick: &GroovePick<'_>, face: usize, runs: [[End; 2]; 2], span: [f64; 2], piece: &Piece<'_>) -> Result<bool> {
    let [from, to] = span;
    for k in BETWEEN {
        let at = from + (to - from) * k;
        let [p, q] = runs.map(|run| lerp(run, at));
        for across in BETWEEN {
            let on_line = piece.at(lerp([(0.0, p), (1.0, q)], across), at);
            if !on_face(pick, face, on_line, piece.zone * ALLOWANCE)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Whether face `f` is flat and runs along `d` but for a slope of at most [`DRIFT_SLOPE`].
fn slopes(pick: &GroovePick<'_>, f: usize, d: [f64; 3]) -> Result<bool> {
    Ok(pick.part.face_plane_normal(f)?.is_some_and(|n| dot(n.value, d).abs() <= DRIFT_SLOPE))
}

/// Whether face `f`, not straight along `d` within the zone tolerance, is read as it lies all the same: the
/// outer face of a plate that tapers in thickness, whose edges are the toe; a flat groove face that strays by
/// no more than two reads of a point may ([`ALLOWANCE`]).
pub(super) fn read_as_it_lies(pick: &GroovePick<'_>, f: usize, d: [f64; 3], zone: f64) -> Result<bool> {
    if f == pick.outer {
        return slopes(pick, f, d);
    }
    Ok(pick.part.face_plane_normal(f)?.is_some() && straight(pick, f, d, zone * ALLOWANCE)?)
}

/// Whether the outer face of `pick`, on a plate that tapers in thickness, lies level across the joint of
/// `frame`, which runs along `d`: a butt joint's.
pub(super) fn level_across(pick: &GroovePick<'_>, frame: &Plane, d: [f64; 3], zone: f64) -> Result<bool> {
    let Some(n) = pick.part.face_plane_normal(pick.outer)? else { return Ok(false) };
    if straight(pick, pick.outer, d, zone)? || !slopes(pick, pick.outer, d)? {
        return Ok(false);
    }
    let [_, up] = affine::frame_axes(d, n.value)?;
    Ok(dot(up, point(frame.y)) > 1.0 - 1e-9)
}

/// The walls of a stretch of a joint at two places along it, away from its ends, where the faces beside it
/// are not read with its own: between flat faces, and ones that twist, each corner lies on one line all along
/// the stretch.
pub(super) struct Stations {
    at: [f64; 2],
    walls: [Walls; 2],
}

impl Stations {
    /// The stretch of `joint` from `lo` to `hi` along the frame's normal; `None` where its walls do not read,
    /// or are not of the same pieces at both places.
    ///
    /// # Errors
    /// As [`piece_walls`]'s.
    pub(super) fn of(picks: [&GroovePick<'_>; 2], joint: &Joint, [lo, hi]: [f64; 2], zone: f64) -> Result<Option<Self>> {
        let eighth = (hi - lo) / 8.0;
        let read = |middle: f64| {
            let piece = Piece { frame: &joint.frame, d: joint.d, along: [middle - eighth, middle + eighth], zone };
            piece_walls(picks, joint.parts, joint.through, &joint.reads, &piece, &mut None)
        };
        let at = [lo + 2.0 * eighth, hi - 2.0 * eighth];
        let (Some(first), Some(last)) = (read(at[0])?, read(at[1])?) else { return Ok(None) };
        // (a round face runs straight along the joint: its arc is the same at both)
        let alike = |s: &Seg2, t: &Seg2| matches!((s, t), (Seg2::Line { .. }, Seg2::Line { .. })) || same(s, t, zone * ALLOWANCE);
        let one = first.iter().zip(&last).all(|(p, q)| p.len() == q.len() && p.iter().zip(q).all(|(s, t)| alike(s, t)));
        Ok(one.then_some(Self { at, walls: [first, last] }))
    }

    /// The walls at `along`.
    pub(super) fn walls_at(&self, along: f64) -> Walls {
        let [from, to] = self.at;
        let [first, last] = &self.walls;
        let line = |p: Vec2, q: Vec2| lerp([(from, p), (to, q)], along);
        std::array::from_fn(|side| {
            let pairs = first[side].iter().zip(&last[side]);
            pairs
                .map(|(s, t)| match (*s, *t) {
                    (Seg2::Line { a, b }, Seg2::Line { a: p, b: q }) => Seg2::Line { a: line(a, p), b: line(b, q) },
                    (arc, _) => arc,
                })
                .collect()
        })
    }
}

/// Where `walls` stand nearest each other at the root: their ends, or two corners nearer than those, the tips of a groove cut from both faces of
/// the parts (its walls run on to the undersides, where it stands open).
pub(super) fn at_root([left, right]: &Walls) -> Option<[Vec2; 2]> {
    let last = [ends(left.last()?).1, ends(right.last()?).1];
    let (mut nearest, mut least) = (last, span(last[0], last[1])?);
    for p in left.iter().map(|s| ends(s).1) {
        for q in right.iter().map(|s| ends(s).1) {
            let gap = span(p, q)?;
            if gap < least - ACCURACY {
                (nearest, least) = ([p, q], gap);
            }
        }
    }
    Some(nearest)
}

/// How far apart `walls` stand at the root ([`at_root`]).
pub(super) fn root_gap(walls: &Walls) -> Option<f64> {
    let [left, right] = at_root(walls)?;
    span(left, right)
}

/// The weld on a stretch of a joint whose walls drift, the sections it goes through, in order, each where it
/// lies along the frame's normal, whether the walls are flat, and its root gap at the stretch's two ends.
pub(super) struct Followed {
    pub(super) body: Body,
    pub(super) sections: Vec<(f64, Region2)>,
    pub(super) flat: bool,
    pub(super) gaps: [f64; 2],
}

/// The fill between the walls of `joint` (`walls_at` a place along it) lofted from `along[0]` to `along[1]`:
/// each end filled as `options` asks, or to the depth there where that changes ([`Joint::options_at`]),
/// straight from corner to corner between them and the places the depths are given at. Where the fill half way
/// along does not lie on those lines the two halves are lofted each on its own. `blend`: the parts of a T joint
/// and how far the toes of the bead run out over them, at each place.
///
/// # Errors
/// [`GrooveRefusal::RootOpeningPastLimit`] at an end; those of a fill and of the kernel.
pub(super) fn body(
    joint: &Joint,
    along: [f64; 2],
    walls_at: &dyn Fn(f64) -> Walls,
    depth_normal: Option<Vec2>,
    options: &FillOptions,
    zone: f64,
    blend: Option<([&GroovePick<'_>; 2], f64)>,
) -> Result<Followed> {
    let tol = zone * ALLOWANCE;
    // (the parts' sides are held against the toes all along the joint, not at one place of no length)
    let whole = Piece { frame: &joint.frame, d: joint.d, along, zone };
    // (the stem's toe where the groove is deepest: its side is whole all along the joint only past there)
    let toes = along.into_iter().filter_map(|at| walls_at(at)[0].first().map(|s| ends(s).0));
    let deepest = toes.min_by(|p, q| p.x.total_cmp(&q.x));
    let region = |at: f64| -> Result<Region2> {
        let mut walls = walls_at(at);
        if joint.level {
            level_ends(&mut walls, tol);
        }
        if depth_normal.is_some() && !joint.through {
            within_opening(&walls, tol)?;
        }
        let [left, right] = &walls;
        let options = joint.options_at(at, options);
        let mut fill = fill_from_root([left, right], depth_normal, &options, joint.lowest)?;
        if let Some((picks, asked)) = blend {
            super::toes::run_out(&mut fill, picks, &super::toes::groove_corner(left, right)?, deepest, options.face, asked, &whole)?;
        }
        Ok(fill.region)
    };
    let (body, sections) = lofted(joint, along, &region, zone)?;
    let gaps = along.map(|at| root_gap(&walls_at(at)).unwrap_or(0.0));
    let (first, last) = (walls_at(along[0]), walls_at(along[1]));
    let flat = first.iter().flatten().zip(last.iter().flatten()).all(|(s, t)| flat_between(s, t));
    Ok(Followed { body, sections, flat, gaps })
}

/// The body through the sections `region` gives along `joint`, from `along[0]` to `along[1]`, and those it goes through, as
/// [`body`] lofts them.
///
/// # Errors
/// Those of `region` and of the kernel.
pub(super) fn lofted(joint: &Joint, along: [f64; 2], region: &dyn Fn(f64) -> Result<Region2>, zone: f64) -> Result<(Body, Vec<(f64, Region2)>)> {
    let filled = |at: f64| -> Result<Section> {
        let piece = Piece { frame: &joint.frame, d: joint.d, along: [at, at], zone };
        let [x, y, z] = piece.in_space(Vec2::new(0.0, 0.0));
        let plane = Plane { origin: Vec3::new(x, y, z), ..joint.frame };
        Ok(Section { at, laid: (plane, region(at)?) })
    };
    let [from, to] = along;
    let mut places = vec![from];
    places.extend(joint.depths.iter().map(|[at, _]| joint.start + at).filter(|at| at - from > zone && to - at > zone));
    places.push(to);
    let sections = places.into_iter().map(&filled).collect::<Result<Vec<_>>>()?;
    let mut pieces = Vec::new();
    let mut through: Vec<(f64, Region2)> = sections.first().map(|s| (s.at, s.laid.1.clone())).into_iter().collect();
    for pair in sections.windows(2) {
        if let [one, other] = pair {
            loft_between(one, other, HALVINGS, &filled, &mut (&mut pieces, &mut through))?;
        }
    }
    let body = match pieces.as_slice() {
        [one] => one.clone(),
        _ => union_all(&pieces.iter().collect::<Vec<_>>())?,
    };
    Ok((body, through))
}

/// Whether the wall from its line `s` at one end to its line `t` at the other is flat: the two run one way. An arc's
/// is round.
fn flat_between(s: &Seg2, t: &Seg2) -> bool {
    let way = |s: &Seg2| match *s {
        Seg2::Line { a, b } => direction_between([a.x, a.y, 0.0], [b.x, b.y, 0.0]),
        _ => None,
    };
    way(s).zip(way(t)).is_some_and(|(s, t)| directions_parallel(s, t, PARALLEL_ANGLE))
}

/// The fill at `at` along the joint, in its plane.
struct Section {
    at: f64,
    laid: (Plane, Region2),
}

/// The lofts from section `from` to section `to`, and the section each ends at, into `made`: one, where the
/// fill half way (`filled`) has its corners half way between theirs; else one for each half, halved at most
/// `left` times.
fn loft_between(
    from: &Section,
    to: &Section,
    left: u8,
    filled: &dyn Fn(f64) -> Result<Section>,
    made: &mut (&mut Vec<Body>, &mut Vec<(f64, Region2)>),
) -> Result<()> {
    let middle = filled((from.at + to.at) / 2.0)?;
    let both = [from.laid.clone(), to.laid.clone()];
    if half_way(from, &middle, to) {
        made.0.push(loft_pinned(&both)?);
    } else if left == 0 {
        // (a corner that begins or ends within this short piece)
        made.0.push(solidcraft_kernel::loft_regions(&both)?);
    } else {
        loft_between(from, &middle, left - 1, filled, made)?;
        return loft_between(&middle, to, left - 1, filled, made);
    }
    made.1.push((to.at, to.laid.1.clone()));
    Ok(())
}

/// Whether each corner of `middle` lies half way between the same corners of `from` and `to`, within the
/// accuracy of a built bead, and the lines and arcs between them are the same.
fn half_way(from: &Section, middle: &Section, to: &Section) -> bool {
    let segs = |s: &Section| s.laid.1.outer.segs.clone();
    let (p, m, q) = (segs(from), segs(middle), segs(to));
    let kind = std::mem::discriminant::<Seg2>;
    p.len() == m.len()
        && q.len() == m.len()
        && p.iter().zip(&q).zip(&m).all(|((p, q), m)| {
            let half = lerp([(0.0, ends(p).0), (1.0, ends(q).0)], 0.5);
            kind(p) == kind(m) && kind(q) == kind(m) && near(half, ends(m).0, ACCURACY)
        })
}

/// Whether butt plates with `walls` stand no farther apart at the root than a groove weld may bridge, at this
/// place along the joint too (AWS D1.1:2025 7.21.4.2).
///
/// # Errors
/// [`GrooveRefusal::RootOpeningPastLimit`].
fn within_opening(walls: &Walls, tol: f64) -> Result<()> {
    let height = |wall: &[Seg2]| {
        let (toe, root) = (ends(wall.first()?).0.y, ends(wall.last()?).1.y);
        Some((toe - root).abs())
    };
    let [left, right] = walls;
    let (Some(opening), Some(l), Some(r)) = (root_gap(walls), height(left), height(right)) else { return Ok(()) };
    let limit = butt_gap_past(l.min(r));
    if opening > limit + tol { Err(GrooveRefusal::RootOpeningPastLimit { opening, limit }) } else { Ok(()) }
}
