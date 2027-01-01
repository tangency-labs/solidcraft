//! A joint in several stretches on one straight line, an opening between each two (a notch, a slot or a
//! mouse hole, #24180 W19): one path, openings and all. Lengths are laid along it and then cut to the
//! stretches (B14-6), so the bead stops at an opening and restarts past it, as a whole weld's does.

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::bead::{self, Chain, End, JointRead};
use solidcraft_kernel::points::point_distance;
use solidcraft_kernel::{Body, FaceSurface, affine, face_surface};

use super::{FilletNotice, FilletRefusal, Result, Stretches, ends_of};
use crate::weld_build::{TOUCH, direct};
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint};

/// The refusal of lengths that all lie over an opening.
const OVER_OPENING: FilletRefusal = FilletRefusal::Invalid(
    "no length of the weld lies on its joint, each lies over an opening in it (a hole, cope or notch): move the weld's start, or make it longer",
);

/// Whether lengths are refused because each lies over an opening ([`told`]).
pub(crate) fn over_opening(why: &FilletRefusal) -> bool {
    *why == OVER_OPENING
}

/// A joint a row is laid on: its ends, its length, and points along it from its start.
type Joint = ([Vec3; 2], f64, Vec<[f64; 3]>);

/// Lengths of a weld with the same end shapes: the shapes, the lengths along its one joint, or each
/// joint's own stretches.
type Group = ([End; 2], Vec<[f64; 2]>, Stretches);

pub(super) fn far(p: [f64; 3], q: [f64; 3]) -> f64 {
    point_distance(p, q).map_or(f64::INFINITY, |d| d.value)
}

/// The place `t` (0 to 1) of the way from `a` to `b`.
pub(crate) fn between([a, b]: [[f64; 3]; 2], t: f64) -> [f64; 3] {
    affine::parallelogram_point(a, affine::translated_point(b, a.map(|v| -v)), [0.0; 3], t, 0.0)
}

pub(super) fn straight(piece: &JointRead, reach: f64) -> bool {
    (far(piece.ends[0], piece.ends[1]) - piece.length).abs() <= reach
}

/// Which of `pieces` lie straight on the line through `line`, in order along it, each with whether it
/// runs against it.
fn along(pieces: &[JointRead], line: [[f64; 3]; 2], reach: f64) -> Vec<(usize, bool)> {
    let [a, b] = line;
    let way = affine::translated_point(b, a.map(|v| -v));
    let whole = affine::distance_along(a, way, b);
    if whole <= 0.0 {
        return Vec::new();
    }
    let mut found: Vec<(f64, usize, bool)> = Vec::new();
    for (i, piece) in pieces.iter().enumerate().filter(|(_, piece)| straight(piece, reach)) {
        let at = piece.ends.map(|p| affine::distance_along(a, way, p) / whole);
        if piece.ends.iter().zip(at).all(|(&p, t)| far(between(line, t), p) <= TOUCH) {
            found.push((at[0].min(at[1]), i, at[1] < at[0]));
        }
    }
    found.sort_by(|x, y| x.0.total_cmp(&y.0));
    found.into_iter().map(|(_, i, back)| (i, back)).collect()
}

/// `pieces` by the straight line they lie on, in order along it, those that meet end to end made one: an
/// opening is left between each two of a line.
pub(crate) fn lines(pieces: &[JointRead]) -> Vec<Vec<[[f64; 3]; 2]>> {
    let mut taken = vec![false; pieces.len()];
    let mut out = Vec::new();
    for (i, piece) in pieces.iter().enumerate() {
        if taken[i] {
            continue;
        }
        let mut line: Vec<[[f64; 3]; 2]> = Vec::new();
        for (k, back) in along(pieces, piece.ends, TOUCH) {
            taken[k] = true;
            let [from, to] = turned(&pieces[k], back).ends;
            match line.last_mut() {
                Some(last) if far(last[1], from) <= TOUCH => last[1] = to,
                _ => line.push([from, to]),
            }
        }
        if !line.is_empty() {
            out.push(line);
        }
    }
    out
}

/// `piece` the way the line runs that it runs against (`back`).
fn turned(piece: &JointRead, back: bool) -> JointRead {
    let [a, b] = piece.ends;
    JointRead { ends: if back { [b, a] } else { [a, b] }, length: piece.length }
}

/// The pieces `group` ([`along`]) and the openings between them as one run: its two ends and its length.
fn hull(pieces: &[JointRead], group: &[(usize, bool)]) -> Option<([[f64; 3]; 2], f64)> {
    let one = |&(i, back): &(usize, bool)| pieces.get(i).map(|piece| turned(piece, back).ends);
    let ends = [one(group.first()?)?[0], one(group.last()?)?[1]];
    Some((ends, far(ends[0], ends[1])))
}

/// Whether the path turns off the line of `group` beside one of its openings: another piece ends there
/// (a wall butted against the joint, which runs on past it, B11-4).
fn turns_off(pieces: &[JointRead], group: &[(usize, bool)], reach: f64) -> bool {
    let Some((ends, _)) = hull(pieces, group) else { return false };
    let own = group.iter().filter_map(|&(i, _)| pieces.get(i)).flat_map(|piece| piece.ends);
    let inner: Vec<[f64; 3]> = own.filter(|&p| ends.iter().all(|&end| far(end, p) > reach)).collect();
    let others = pieces.iter().enumerate().filter(|(i, _)| group.iter().all(|(own, _)| own != i));
    others.flat_map(|(_, piece)| piece.ends).any(|p| inner.iter().any(|&q| far(p, q) <= reach))
}

/// `pieces` in groups, each the pieces of one of `joints` (the joint each piece is of) that lie on one
/// line with an opening between them, or a piece alone; a group at its first piece's place, along the way
/// that runs.
fn groups(pieces: &[JointRead], joints: &[usize], reach: f64) -> Vec<Vec<(usize, bool)>> {
    let mut taken = vec![false; pieces.len()];
    let mut out = Vec::new();
    for (i, piece) in pieces.iter().enumerate() {
        if taken[i] {
            continue;
        }
        let mut group = if straight(piece, reach) { along(pieces, piece.ends, reach) } else { Vec::new() };
        group.retain(|&(k, _)| !taken[k] && joints.get(k) == joints.get(i));
        let metal: f64 = group.iter().filter_map(|&(k, _)| pieces.get(k)).map(|piece| piece.length).sum();
        let open = hull(pieces, &group).is_some_and(|(_, length)| length.is_finite() && length - metal > TOUCH);
        if group.len() < 2 || !open || turns_off(pieces, &group, reach) {
            group = vec![(i, false)];
        }
        for &(k, _) in &group {
            taken[k] = true;
        }
        out.push(group);
    }
    out
}

/// The run each of `pieces` is of, named by one of `joints` (the joint each is of): its joint's, one run
/// with a joint past a slit no wider than a gap a fillet bridges, along one edge of a face both lie on (a
/// web over two plates, B14-5), and with one past a notch of any width that cuts it, faces and all
/// ([`notched`]). `on`: the two faces (part, face) of each. Two webs in line on one plate share no such
/// edge, and stay two runs.
fn past_slits(parts: &[&Body], on: &[Option<[(usize, usize); 2]>], pieces: &[JointRead], joints: &[usize], reach: f64) -> Vec<usize> {
    let mut runs = joints.to_vec();
    for (i, a) in pieces.iter().enumerate() {
        for (k, b) in pieces.iter().enumerate().skip(i + 1) {
            let (Some(&one), Some(&two)) = (runs.get(i), runs.get(k)) else { continue };
            let slit = a.ends.iter().flat_map(|&p| b.ends.map(|q| far(p, q))).fold(f64::INFINITY, f64::min);
            let (Some(Some(first)), Some(Some(second))) = (on.get(i), on.get(k)) else { continue };
            if one == two {
                continue;
            }
            let both = first.iter().filter(|face| second.contains(face));
            let mut both = both.filter_map(|&(part, face)| Some((*parts.get(part)?, face)));
            if (slit <= DEFAULT_REACH_MM && both.any(|(part, face)| one_edge(part, face, &[*a, *b], reach)))
                || notched(parts, [first, second], &[*a, *b])
            {
                runs.iter_mut().filter(|run| **run == two).for_each(|run| *run = one);
            }
        }
    }
    runs
}

/// Whether both of `pieces` lie on one straight edge of face `face` of `part`, which so runs on between them.
fn one_edge(part: &Body, face: usize, pieces: &[JointRead; 2], reach: f64) -> bool {
    part.edge_faces_and_points().iter().filter(|(faces, _)| faces.contains(&(face as u32))).any(|(_, points)| {
        let (Some(a), Some(b)) = (points.first(), points.last()) else { return false };
        let [a, b] = [a, b].map(|p| [p.x, p.y, p.z]);
        let within = |p: [f64; 3]| far(a, p) + far(p, b) <= far(a, b) + TOUCH;
        along(pieces, [a, b], reach).len() == 2 && pieces.iter().flat_map(|piece| piece.ends).all(within)
    })
}

/// Whether `pieces`, each between the two faces (part, face) `on` says, are one joint that a notch cuts in
/// two, faces and all: a lap's edge, a web over a groove in its plate. They lie on one line, on flush faces of
/// the same two parts, and one of the parts has a face that runs on past the notch beside them both (the
/// lap's underside, the web's foot). Two feet with undersides of their own are two joints.
pub(crate) fn notched(parts: &[&Body], on: [&[(usize, usize); 2]; 2], pieces: &[JointRead; 2]) -> bool {
    let [&[a, b], second] = on;
    let of = |part: usize| second.iter().find(|face| face.0 == part).copied();
    let (Some(c), Some(d)) = (of(a.0), of(b.0)) else { return false };
    let [one, two] = pieces;
    if a.0 == b.0 || along(pieces, one.ends, TOUCH).len() != 2 {
        return false;
    }
    let pairs = [(a, c), (b, d)].map(|((part, f), (_, g))| (parts.get(part).copied(), f, g));
    let flush = |part: &Body, f: usize, g: usize| f == g || part.faces_flush_with(f, &[g]).is_ok_and(|on| !on.is_empty());
    // the faces across the edge of face `face` that runs along all of `piece`
    let across = |part: &Body, face: usize, piece: &JointRead| -> Vec<u32> {
        let mut found = Vec::new();
        for (faces, points) in part.edge_faces_and_points() {
            let (Some(from), Some(to)) = (points.first(), points.last()) else { continue };
            let [from, to] = [from, to].map(|p| [p.x, p.y, p.z]);
            let holds = |p: [f64; 3]| far(from, p) + far(p, to) <= far(from, to) + TOUCH;
            if faces.contains(&(face as u32)) && piece.ends.into_iter().all(holds) {
                found.extend(faces.into_iter().filter(|&other| other != face as u32));
            }
        }
        found
    };
    pairs.iter().all(|&(part, f, g)| part.is_some_and(|part| flush(part, f, g)))
        && pairs.iter().any(|&(part, f, g)| {
            part.is_some_and(|part| {
                let first = across(part, f, one);
                across(part, g, two).iter().any(|face| first.contains(face))
            })
        })
}

/// How long the openings between `pieces` of one joint are together.
pub(super) fn open_length(pieces: &[JointRead], reach: f64) -> f64 {
    let open = |group: &Vec<(usize, bool)>| {
        let metal: f64 = group.iter().filter_map(|&(k, _)| pieces.get(k)).map(|piece| piece.length).sum();
        hull(pieces, group).map_or(0.0, |(_, length)| length - metal)
    };
    groups(pieces, &vec![0; pieces.len()], reach).iter().filter(|group| group.len() > 1).map(open).sum()
}

/// Those of `pieces` that lie on the line through `line`, in order along it and running its way.
pub(super) fn on_line(pieces: &[JointRead], line: [[f64; 3]; 2], reach: f64) -> Vec<JointRead> {
    along(pieces, line, reach).into_iter().filter_map(|(i, back)| Some(turned(pieces.get(i)?, back))).collect()
}

/// `spans`, fractions of the run over the pieces `group` and their openings, on each piece as fractions
/// of it from its own start.
fn shared(pieces: &[JointRead], group: &[(usize, bool)], spans: &[[f64; 2]]) -> Vec<Vec<[f64; 2]>> {
    // the pieces and the openings between them, in turn, as joints end to end
    let (mut lengths, mut order) = (Vec::new(), Vec::new());
    let mut last: Option<[f64; 3]> = None;
    for &(i, back) in group {
        let Some(piece) = pieces.get(i) else { continue };
        let [from, to] = turned(piece, back).ends;
        if let Some(last) = last {
            order.push((lengths.len(), false));
            lengths.push(far(last, from));
        }
        order.push((lengths.len(), back));
        lengths.push(piece.length);
        last = Some(to);
    }
    let ends = hull(pieces, group).map_or([[0.0; 3]; 2], |(ends, _)| ends);
    let chain = Chain { order, length: lengths.iter().sum(), ends };
    bead::chain_stretches(&chain, &lengths, spans).into_iter().step_by(2).map(Option::unwrap_or_default).collect()
}

/// [`shared`] for pieces in order along their line and running its way ([`on_line`], [`runs`]).
pub(crate) fn cut(pieces: &[JointRead], spans: &[[f64; 2]]) -> Vec<Vec<[f64; 2]>> {
    let group: Vec<(usize, bool)> = (0..pieces.len()).map(|i| (i, false)).collect();
    shared(pieces, &group, spans)
}

/// How far short of an opening a bead stops (mm) where the kernel refuses it right up to the opening: the rim
/// of a round hole under the web leans in under the bead's last hundredths ([`left_by`]).
pub(super) const SHORT_OF: [f64; 2] = [0.0, 0.05];

/// A joint's own end that leans, or that the parts give a little short, is no opening (mm).
const END_LEANS: f64 = 0.1;

/// The stretches the openings in `parts` leave of the straight joint `ends` between their flat faces `faces`,
/// as fractions of it, each `short` of an opening: those the kernel finds only when it proves the bead, its
/// joints being read at a few places ([`direct::straight_runs_proved`]). `None` where nothing opens it, or
/// nothing is left of it, or its faces are not flat.
pub(super) fn left_by(parts: [&Body; 2], faces: [usize; 2], ends: [[f64; 3]; 2], short: f64) -> Option<Vec<[f64; 2]>> {
    let normal = |i: usize| match face_surface(parts[i], faces[i]) {
        Some(FaceSurface::Plane { normal, .. }) => {
            let n = normal.vec();
            Some([n.x, n.y, n.z])
        }
        _ => None,
    };
    let (n, m) = (normal(0)?, normal(1)?);
    let o = [0.0; 3];
    // the unit way out over the face of normal `n`, square to the joint
    let out = |n: [f64; 3], m: [f64; 3]| affine::directed_unit(affine::parallelogram_point(m, n, o, -affine::distance_along(o, n, m), 0.0));
    let [a, b] = ends;
    let length = far(a, b);
    let way = affine::directed_unit(affine::translated_point(b, a.map(|v| -v)))?;
    let runs = direct::straight_runs_proved(parts, a, way, [out(n, m)?, out(m, n)?], [0.0, length])?;
    let left: Vec<[f64; 2]> = runs
        .iter()
        .map(|&[from, to]| {
            let start = if from <= END_LEANS { 0.0 } else { (from + short) / length };
            [start, if to >= length - END_LEANS { 1.0 } else { (to - short) / length }]
        })
        .filter(|[from, to]| (to - from) * length > END_LEANS)
        .collect();
    (!left.is_empty() && left != [[0.0, 1.0]]).then_some(left)
}

/// The lengths `groups`, each joint's own cut to what is `left` of that joint ([`left_by`]; none: all of it).
pub(super) fn cut_to(groups: &[Group], left: &[Option<Vec<[f64; 2]>>]) -> Vec<Group> {
    let both = |own: &[[f64; 2]], left: &[[f64; 2]]| -> Vec<[f64; 2]> {
        let each = own.iter().flat_map(|&[p, q]| left.iter().map(move |&[a, b]| [p.max(a), q.min(b)]));
        each.filter(|[from, to]| to > from).collect()
    };
    let cut = |(shapes, spans, on_each): &Group| -> Group {
        let own = |i: usize| match on_each.get(i) {
            Some(own) => own.clone(),
            // (the same spans on every joint; none: the whole of it)
            None => (!spans.is_empty()).then(|| spans.clone()),
        };
        let on = left.iter().enumerate().map(|(i, left)| match (own(i), left) {
            (Some(own), Some(left)) => Some(both(&own, left)),
            (own, left) => own.or_else(|| left.clone()),
        });
        (*shapes, Vec::new(), on.collect())
    };
    groups.iter().map(cut).collect()
}

/// What the user is told where openings leave `laid` (its pieces) of the `asked` mm of lengths on joint
/// `joint`: nothing where no opening cuts one of them.
///
/// # Errors
/// [`FilletRefusal::Invalid`] where they leave none.
pub(crate) fn told(joint: usize, asked: f64, laid: &[JointRead]) -> Result<Option<FilletNotice>> {
    if laid.is_empty() {
        return Err(OVER_OPENING);
    }
    let (stretches, length) = bead::stretches(laid, TOUCH);
    Ok((asked - length > TOUCH).then_some(FilletNotice::StopsAtGap { joint, stretches, length }))
}

/// What the user is told of joint `joint` welded whole on its stretches `runs`, an opening between them.
pub(crate) fn stop(joint: usize, runs: &[JointRead]) -> Option<FilletNotice> {
    let (stretches, length) = bead::stretches(runs, TOUCH);
    (stretches > 1).then_some(FilletNotice::StopsAtGap { joint, stretches, length })
}

/// The runs of found joints.
pub(crate) fn runs(joints: &[FoundJoint]) -> Vec<JointRead> {
    joints.iter().map(|joint| JointRead { ends: joint.path, length: far(joint.path[0], joint.path[1]) }).collect()
}

/// The stretches of joint `one` among the `joints` found between two parts: those between its two faces
/// on its line, in order along it and running its way. The joint alone where no opening cuts it.
pub(crate) fn mates(joints: &[FoundJoint], one: &FoundJoint) -> Vec<FoundJoint> {
    let same: Vec<FoundJoint> =
        joints.iter().filter(|j| j.arc.is_none() && one.arc.is_none() && j.kind == one.kind && j.faces == one.faces).cloned().collect();
    let found = in_line(&same, one);
    if found.is_empty() { vec![one.clone()] } else { found }
}

/// Those of `joints` that lie on the line of `one`, in order along it, each the way that runs.
pub(crate) fn in_line(joints: &[FoundJoint], one: &FoundJoint) -> Vec<FoundJoint> {
    along(&runs(joints), one.path, TOUCH)
        .into_iter()
        .filter_map(|(i, back)| {
            let joint = joints.get(i)?.clone();
            let ([a, b], [g, h]) = (joint.path, joint.gap);
            Some(if back { FoundJoint { path: [b, a], gap: [h, g], ..joint } } else { joint })
        })
        .collect()
}

/// The joints a weld's lengths are laid on, a joint's pieces beside an opening made one.
pub(super) struct Paths {
    /// Each joint, over its openings.
    pub(super) each: Vec<Joint>,
    /// The pieces of each of `each`, by their places in `pieces`, and whether it runs against them.
    of: Vec<Vec<(usize, bool)>>,
    pieces: Vec<JointRead>,
    /// The joint each piece is of, as the user counts them.
    joints: Vec<usize>,
}

impl Paths {
    /// Over the pieces `each`, each of the joint `joints` says.
    pub(super) fn over(each: Vec<Joint>, joints: Vec<usize>, reach: f64) -> Self {
        Self::of_runs(each, joints, reach, |_, joints| joints.to_vec())
    }

    /// [`Paths::over`] for joints among `parts`, each between the faces `on` says: one path over a slit
    /// between two of them as well ([`past_slits`]).
    pub(super) fn among(parts: &[&Body], on: &[Option<[(usize, usize); 2]>], each: Vec<Joint>, joints: Vec<usize>, reach: f64) -> Self {
        Self::of_runs(each, joints, reach, |pieces, joints| past_slits(parts, on, pieces, joints, reach))
    }

    /// [`Paths::over`], the pieces that may be one path named alike by `runs` (from the pieces and the
    /// joint each is of).
    fn of_runs(each: Vec<Joint>, joints: Vec<usize>, reach: f64, runs: impl Fn(&[JointRead], &[usize]) -> Vec<usize>) -> Self {
        let pieces: Vec<JointRead> = each.iter().map(|(ends, length, _)| JointRead { ends: ends_of(*ends), length: *length }).collect();
        let of = groups(&pieces, &runs(&pieces, &joints), reach);
        let made = of
            .iter()
            .filter_map(|group| match group[..] {
                [(i, _)] => each.get(i).cloned(),
                _ => hull(&pieces, group).map(|(ends, length)| (ends.map(Vec3::from), length, ends.to_vec())),
            })
            .collect();
        Self { each: made, of, pieces, joints }
    }

    /// The joint each of `each` is of, as the user counts them.
    pub(super) fn numbers(&self) -> Vec<usize> {
        let of = |group: &Vec<(usize, bool)>| group.first().and_then(|&(i, _)| self.joints.get(i)).copied().unwrap_or(1);
        self.of.iter().map(of).collect()
    }

    /// How long the slits between two joints of one path are together.
    pub(super) fn slits(&self) -> f64 {
        let ends = |(i, back): (usize, bool)| self.pieces.get(i).map(|piece| turned(piece, back).ends);
        let slit = |two: &[(usize, bool)]| -> Option<f64> {
            let [a, b] = *two else { return None };
            (self.joints.get(a.0) != self.joints.get(b.0)).then_some(far(ends(a)?[1], ends(b)?[0]))
        };
        self.of.iter().flat_map(|group| group.windows(2)).filter_map(slit).sum()
    }

    /// Whether a joint runs over an opening.
    pub(super) fn opened(&self) -> bool {
        self.of.iter().any(|group| group.len() > 1)
    }

    /// The lengths `groups` laid on [`Paths::each`], cut to the pieces: each piece's own stretches. Where
    /// `tell`, with the notice of the lengths an opening cuts ([`told`]).
    // shortcut: a length with two unlike ends that starts on a piece run one way and ends on one run the
    // other is a group a way; none is known, one part's edges beside an opening run alike
    pub(super) fn on_pieces(&self, groups: Vec<Group>, tell: bool, notices: &mut Vec<FilletNotice>) -> Result<Vec<Group>> {
        let mut out: Vec<Group> = Vec::new();
        let (mut asked, mut laid) = (0.0, Vec::new());
        for (shapes, spans, on_each) in groups {
            // (a piece run against its joint takes the end shapes the other way round)
            let mut own: [Stretches; 2] = [vec![Some(Vec::new()); self.pieces.len()], vec![Some(Vec::new()); self.pieces.len()]];
            for (k, group) in self.of.iter().enumerate() {
                // (none: the whole of it)
                let on = if !on_each.is_empty() {
                    on_each.get(k).cloned().flatten()
                } else if spans.is_empty() {
                    None
                } else {
                    Some(spans.clone())
                };
                let length = self.each.get(k).map_or(0.0, |joint| joint.1);
                asked += on.as_ref().map_or(length, |on| on.iter().map(|[from, to]| (to - from) * length).sum());
                if let [(i, _)] = group[..] {
                    own[0][i] = on;
                    continue;
                }
                let on = on.unwrap_or_else(|| vec![[0.0, 1.0]]);
                for (&(i, back), stretch) in group.iter().zip(shared(&self.pieces, group, &on)) {
                    own[usize::from(back && shapes[0] != shapes[1])][i] = Some(stretch);
                }
            }
            for (stretches, shapes) in own.into_iter().zip([shapes, [shapes[1], shapes[0]]]) {
                let bits = self.bits(&stretches);
                if !bits.is_empty() {
                    laid.extend(bits);
                    out.push((shapes, Vec::new(), stretches));
                }
            }
        }
        let first = self.of.iter().find(|group| group.len() > 1).and_then(|group| group.first()).and_then(|&(i, _)| self.joints.get(i));
        let said = told(first.copied().unwrap_or(1), asked, &laid)?;
        notices.extend(said.filter(|_| tell));
        Ok(out)
    }

    /// The pieces of bead `stretches` (each piece's own) are.
    fn bits(&self, stretches: &Stretches) -> Vec<JointRead> {
        let bit = |piece: &JointRead, [from, to]: [f64; 2]| JointRead {
            ends: [between(piece.ends, from), between(piece.ends, to)],
            length: (to - from) * piece.length,
        };
        let of = |(piece, own): (&JointRead, &Option<Vec<[f64; 2]>>)| match own {
            Some(own) => own.iter().map(|&span| bit(piece, span)).collect(),
            None => vec![*piece],
        };
        self.pieces.iter().zip(stretches).flat_map(of).collect()
    }

    /// The lines `stretches` (each piece's own) run along.
    pub(super) fn lines(&self, stretches: &Stretches) -> Vec<[[f64; 3]; 2]> {
        self.bits(stretches).iter().map(|bit| bit.ends).collect()
    }
}
