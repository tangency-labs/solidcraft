//! Which joints an edge weld's picks name where two flush ends are not the whole of it (W396):
//! - three or more sheets side by side ([`caps`]): a bead on each seam picked, and one cap over the
//!   sheets where two of those beads would lie on each other or the width asked reaches further;
//! - a seam broken by a notch, one piece of it picked ([`past_notch`]), and lengths on it, one row over all its
//!   pieces ([`one_run`], [`notched`]);
//! - faces picked at a corner, a lap's step ([`names_corner`]).
//!
//! shortcut: straight flat ends level with each other, each part once in the stack; upgrade when a
//! stack turns round a bend or a rounded corner, or a hem holds a sheet between its legs.

pub(super) mod notched;

use cad_geom::run;
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{Body, affine};

use super::{
    BuiltWeld, DEFAULT_REACH_MM, EDGE_MELT, EdgeAsked, EdgeEnd, FoundJoint, JointKind, Level, NEIGHBOUR_REACH, Picked, Result, TOUCH, WeldNotice,
    boxes_beyond, cut, distance_within, dot, edge_joined, edge_round, edge_weld_found_as, far_or_told, find_joints, named, openings, row_not_shown,
    run_length, to_segment, vadd, vscale, vsub, vunit,
};
use crate::weld::WeldSettings;
use crate::weld_edge::{EdgePlate, EdgeRun, EdgeSide, far_joint, free_ends, sheet_at, stack_weld};

/// What an edge weld says of faces that meet in a corner.
pub(super) const IN_A_CORNER: &str =
    "no joint for an edge weld at the faces picked: they meet in a corner, which takes a fillet weld; an edge weld runs along two flush ends";

/// One bead of an edge weld over sheets side by side.
#[derive(Clone)]
pub(super) struct Cap {
    /// The sheets it lies over, in order across, as places in `parts`, and each one's end face.
    sheets: Vec<(usize, usize)>,
    /// The joint between each two of them, along the bead.
    seams: Vec<FoundJoint>,
    /// Over three or more: the bead's middle line and its width.
    over: Option<([[f64; 3]; 2], f64)>,
}

impl Cap {
    /// The two parts whose joint the bead's run is told by: the same two wherever the stack is read
    /// from, so runs that meet at a corner of the sheets share a point there.
    fn pair(&self) -> [usize; 2] {
        self.led().1
    }

    /// The joint of [`Cap::pair`].
    pub(super) fn seam(&self) -> &FoundJoint {
        &self.seams[self.led().0]
    }

    /// [`Cap::seam`] on `side`: the other side's at the sheets' far ends.
    pub(super) fn seam_on(&self, parts: &[(&str, &Body)], side: EdgeSide) -> Result<FoundJoint> {
        if side != EdgeSide::Other {
            return Ok(self.seam().clone());
        }
        let k = self.led().0;
        Ok(far_joint([k, k + 1].map(|i| parts[self.sheets[i].0].1), self.seam())?)
    }

    /// The bead as the other side has it: up to a notch in the sheets' far ends, and on after it ([`clear_behind`]).
    /// shortcut: where a notch is in some of the sheets only, none of them is welded beside it, told; upgrade when a stack is
    /// welded there on the sheets that go on.
    pub(super) fn behind(&self, parts: &[(&str, &Body)]) -> Vec<Self> {
        let pairs = self.sheets.windows(2).map(|w| [parts[w[0].0].1, parts[w[1].0].1]);
        let clear = pairs.zip(&self.seams).map(|(pair, seam)| clear_behind(pair, seam)).filter(|clear| !clear.is_empty());
        let long = run_length(self.seam().path);
        let mut spans: Option<Vec<[f64; 2]>> = None;
        for clear in clear {
            let shared = |[a, b]: [f64; 2]| clear.iter().map(move |&[from, to]| [from.max(a), to.min(b)]);
            let both = |span: [f64; 2]| shared(span).filter(move |[from, to]| (to - from) * long > TOUCH);
            spans = Some(spans.unwrap_or_else(|| vec![[0.0, 1.0]]).into_iter().flat_map(both).collect());
        }
        let Some(spans) = spans else { return vec![self.clone()] };
        let on = |span: [f64; 2]| Self {
            sheets: self.sheets.clone(),
            seams: self.seams.iter().map(|seam| cut(seam, span)).collect(),
            over: self.over.map(|(line, wide)| (span.map(|t| openings::between(line, t)), wide)),
        };
        spans.into_iter().map(on).collect()
    }

    fn led(&self) -> (usize, [usize; 2]) {
        let sorted = |w: &[(usize, usize)]| [w[0].0.min(w[1].0), w[0].0.max(w[1].0)];
        self.sheets.windows(2).map(sorted).enumerate().min_by_key(|&(_, pair)| pair).unwrap_or_default()
    }
}

/// The faces of `body` that `p` names: an edge's two, or the face.
fn faces_of(body: &Body, p: &Picked) -> Vec<usize> {
    if p.edge { body.topology().edge_face_pair(p.index).map_or(Vec::new(), |f| f.iter().map(|&f| f as usize).collect()) } else { vec![p.index] }
}

/// Whether `joint` runs along the face `p` is on (`first`: the part found as part 0).
fn beside(joint: &FoundJoint, p: &Picked, first: usize) -> bool {
    joint.faces.iter().any(|f| (f.part == 0) == (p.part == first) && f.face == p.index)
}

/// What an edge weld along `laid` between `pair` leaves bare of the same joints: their pieces in line past
/// a notch, which nobody picked. Only the piece clicked is welded, the others told (AlexanderMech, 22 Dec).
pub(super) fn past_notch(s: &WeldSettings, pair: [&Body; 2], laid: &[FoundJoint]) -> Option<WeldNotice> {
    // (weld all found joints gives each piece a weld of its own)
    if s.stretch.is_some() || s.contact.is_some() {
        return None;
    }
    let straight = |j: &&FoundJoint| j.kind == JointKind::Flush && j.arc.is_none();
    let joints = find_joints(pair, DEFAULT_REACH_MM).ok()?;
    let bare: Vec<[[f64; 3]; 2]> = joints
        .iter()
        .filter(straight)
        .filter(|k| !laid.iter().any(|j| j.path == k.path) && laid.iter().filter(straight).any(|j| in_line(j, k)))
        .map(|k| k.path)
        .collect();
    not_picked(&bare)
}

/// The straight joints `joints` as one run, where they lie on one line: from the first one's start to the last one's
/// end, the notches between them in it, and the joints in order along it. `None` where they do not.
pub(super) fn one_run(joints: &[FoundJoint]) -> Option<(FoundJoint, Vec<FoundJoint>)> {
    let first = joints.first()?;
    if joints.iter().any(|j| j.arc.is_some() || !in_line(first, j)) {
        return None;
    }
    let pieces = openings::in_line(joints, first);
    let (from, to) = (pieces.first()?, pieces.last()?);
    let run = FoundJoint { path: [from.path[0], to.path[1]], gap: [from.gap[0], to.gap[1]], ..first.clone() };
    Some((run, pieces))
}

/// Joints a row of lengths is laid on, each with the end shapes set for it.
type Bits = (Vec<FoundJoint>, Vec<[Option<End>; 2]>);

/// The lengths `spans` of `run` (fractions of it, `ends` their end shapes) on its `pieces` ([`one_run`]): what lies over
/// a notch between them is left out.
pub(super) fn on_pieces(run: &FoundJoint, pieces: &[FoundJoint], spans: &[[f64; 2]], ends: &[[Option<End>; 2]]) -> Bits {
    if matches!(pieces, [one] if one.path == run.path) {
        return (spans.iter().map(|&span| cut(run, span)).collect(), ends.to_vec());
    }
    let [a, b] = run.path;
    let way = affine::translated_point(b, a.map(|v| -v));
    let whole = affine::distance_along(a, way, b);
    let place = |piece: &FoundJoint| piece.path.map(|p| affine::distance_along(a, way, p) / whole);
    let long = run_length(run.path);
    let (mut laid, mut shapes) = (Vec::new(), Vec::new());
    for (k, &[from, to]) in spans.iter().enumerate() {
        for piece in pieces {
            let [start, end] = place(piece);
            let (lo, hi) = (from.max(start), to.min(end));
            if (hi - lo) * long > TOUCH {
                laid.push(cut(piece, [lo, hi].map(|t| (t - start) / (end - start))));
                shapes.push(ends.get(k).copied().unwrap_or_default());
            }
        }
    }
    (laid, shapes)
}

/// [`on_pieces`] on the other side of the weld on `pieces` between `pair`: along the sheets' far ends, which the notch may
/// not reach, or which may have one of their own. `None` where neither side has one, or no joint is found there.
pub(super) fn behind(pair: [&Body; 2], run: &FoundJoint, pieces: &[FoundJoint], spans: &[[f64; 2]], ends: &[[Option<End>; 2]]) -> Option<Bits> {
    let first = pieces.first()?;
    let found = find_joints(pair, DEFAULT_REACH_MM).ok()?;
    // (the far ends are looked for behind the middle of a joint and nearer its ends: behind the middle a notch of theirs may
    // be, whose floors lie side by side too. Those that go on longest along the joint are the ends)
    let mut longest: Option<(f64, usize, [FoundJoint; 2], Vec<FoundJoint>)> = None;
    for (k, part) in [[0.0, 1.0], [0.0, 0.25], [0.75, 1.0]].into_iter().enumerate() {
        let near = cut(first, part);
        let Ok(far) = far_joint(pair, &near) else { continue };
        let on: Vec<FoundJoint> = found.iter().filter(|j| j.kind == JointKind::Flush && j.arc.is_none() && in_line(&far, j)).cloned().collect();
        let there = openings::in_line(&on, &far);
        let long: f64 = there.iter().map(|j| run_length(j.path)).sum();
        if long > longest.as_ref().map_or(0.0, |one| one.0) + TOUCH {
            longest = Some((long, k, [near, far], there));
        }
    }
    let (_, place, [near, far], there) = longest?;
    // (in one piece, found behind the middle: nothing to leave out)
    if place == 0 && pieces.len() == 1 && there.len() == 1 {
        return None;
    }
    let path = run.path.map(|p| affine::parallelogram_point(p, far.path[0], near.path[0], 1.0, -1.0));
    Some(on_pieces(&FoundJoint { path, ..far }, &there, spans, ends))
}

/// Where along the straight `joint` between `pair`, as fractions of it, the sheets have their far ends behind it: up to each
/// notch in those and on after it. Empty where none cuts them.
fn clear_behind(pair: [&Body; 2], joint: &FoundJoint) -> Vec<[f64; 2]> {
    if joint.arc.is_some() {
        return Vec::new();
    }
    let Some((far, _)) = behind(pair, joint, std::slice::from_ref(joint), &[[0.0, 1.0]], &[]) else { return Vec::new() };
    // (pieces that meet end to end are one)
    let runs = openings::lines(&openings::runs(&far));
    runs.into_iter().flatten().filter_map(|piece| run::fractions(joint.path, piece, TOUCH)).collect()
}

/// `joint` in the stretches of [`clear_behind`]: a weld laid whole on the other side lay on the notch's floor, inside the
/// sheets, all along the joint (W674).
pub(super) fn clear_of_notches(pair: [&Body; 2], joint: &FoundJoint) -> Vec<FoundJoint> {
    let clear = clear_behind(pair, joint);
    if clear.is_empty() { vec![joint.clone()] } else { clear.into_iter().map(|span| cut(joint, span)).collect() }
}

/// The words of [`behind_told`] before the lengths.
const BEHIND: &str = "On the other side a hole or a notch takes part of the joint:";

/// What is told of an edge weld laid whole along `joints` where notches in the sheets' far ends leave only `left` of them on
/// the other side; for the weld list too where that is its only side (`alone`).
pub(super) fn behind_told(joints: &[FoundJoint], left: &[FoundJoint], alone: bool) -> Vec<WeldNotice> {
    let straight = |on: &[FoundJoint]| on.iter().map(|j| run_length(j.path)).sum::<f64>();
    let all: f64 = joints.iter().map(|j| j.arc.map_or_else(|| run_length(j.path), |arc| arc.radius * arc.sweep)).sum();
    let gone = straight(joints) - straight(left);
    if gone <= TOUCH {
        return Vec::new();
    }
    let length = all - gone;
    let words = WeldNotice::Curved(format!("{BEHIND} {length:.2} mm of {all:.2} mm is welded there."));
    std::iter::once(words).chain(alone.then_some(WeldNotice::BeadsLaid { beads: left.len(), length })).collect()
}

/// Whether `notice` is the words of [`behind_told`].
pub(super) fn tells_behind(notice: &WeldNotice) -> bool {
    matches!(notice, WeldNotice::Curved(told) if told.starts_with(BEHIND))
}

/// Whether the straight joint `k` runs on the line of `j`, open to the same side.
pub(super) fn in_line(j: &FoundJoint, k: &FoundJoint) -> bool {
    let Some(along) = vunit(vsub(j.path[1], j.path[0])) else { return false };
    let off = |q: [f64; 3]| {
        let w = vsub(q, j.path[0]);
        run_length([w, vscale(along, dot(w, along))])
    };
    dot(vsub(j.air, k.air), vsub(j.air, k.air)).sqrt() <= TOUCH && k.path.iter().all(|&q| off(q) <= TOUCH)
}

/// What the user is told of the pieces `bare` of a joint past a notch, which nobody picked.
pub(super) fn not_picked(bare: &[[[f64; 3]; 2]]) -> Option<WeldNotice> {
    not_picked_long(&bare.iter().map(|&path| run_length(path)).collect::<Vec<f64>>())
}

/// The words of [`not_picked`] before the lengths.
const GOES_ON: &str = "The joint goes on in line past a notch: only the piece picked is in this weld. Not in it:";

/// [`not_picked`] of pieces so long.
pub(super) fn not_picked_long(bare: &[f64]) -> Option<WeldNotice> {
    let lengths: Vec<String> = bare.iter().map(|length| format!("{length:.2} mm")).collect();
    (!bare.is_empty()).then(|| WeldNotice::Curved(format!("{GOES_ON} {}. Pick it too if it has no weld yet.", lengths.join(", "))))
}

/// [`not_picked`] on a mitre, whose parts' sides may run on beside the notch: only its edge names a piece.
pub(super) fn edge_not_picked(bare: &[[[f64; 3]; 2]]) -> Option<WeldNotice> {
    let lengths: Vec<String> = bare.iter().map(|&path| format!("{:.2} mm", run_length(path))).collect();
    (!bare.is_empty()).then(|| WeldNotice::Curved(format!("{GOES_ON} {}. Click its edge on the seam too if it has no weld yet.", lengths.join(", "))))
}

/// Whether `notice` is one of [`not_picked`]'s.
pub(super) fn tells_not_picked(notice: &WeldNotice) -> bool {
    matches!(notice, WeldNotice::Curved(told) if told.starts_with(GOES_ON))
}

/// Whether the face `p` picks for an edge weld lies at an inside corner of `joints`, nearer than the
/// flush `joint` elsewhere on the parts: a lap's step picked is not the sheets' flush sides (B28-7).
pub(super) fn names_corner(s: &WeldSettings, p: &Picked, joints: &[FoundJoint], joint: &FoundJoint, first: usize, reach: f64) -> bool {
    let Some(q) = p.at.filter(|_| s.weld_type == "edge" && !p.edge) else { return false };
    let off = to_segment(q, joint.path);
    joint.kind == JointKind::Flush
        && off > reach
        && !beside(joint, p, first)
        && joints.iter().any(|j| j.kind == JointKind::InsideCorner && beside(j, p, first) && to_segment(q, j.path) < off)
}

/// Whether an edge weld's `picks` are all faces at an inside corner of `pair`: why it has no joint.
pub(super) fn only_corners(s: &WeldSettings, picks: &[Picked], pair: [&Body; 2], first: usize) -> bool {
    let at_corner = |joints: &[FoundJoint], p: &Picked| !p.edge && joints.iter().any(|j| j.kind == JointKind::InsideCorner && beside(j, p, first));
    s.weld_type == "edge" && find_joints(pair, DEFAULT_REACH_MM).is_ok_and(|joints| picks.iter().all(|p| at_corner(&joints, p)))
}

/// Two of the parts a weld over three or more names, whose joint its symbol stands on.
pub(super) fn first_pair(s: &WeldSettings, parts: &[(&str, &Body)], picks: &[Picked]) -> Option<[usize; 2]> {
    caps(s, parts, picks)?.first().map(Cap::pair)
}

/// The beads of an edge weld whose picks name more than one joint of two sheets side by side, or whose
/// width reaches past them onto a third. `None` for any other: two parts and the joints between them,
/// or picks that are not all found on flush ends.
pub(super) fn caps(s: &WeldSettings, parts: &[(&str, &Body)], picks: &[Picked]) -> Option<Vec<Cap>> {
    if s.weld_type != "edge" || s.stretch.is_some() || picks.iter().any(|p| p.at.is_none() || edge_round::may_be_round(parts, p)) {
        return None;
    }
    let width = s.size.get("w").copied().filter(|w| w.is_finite() && *w > 0.0);
    let reach = width.map_or(DEFAULT_REACH_MM, |w| w.clamp(DEFAULT_REACH_MM, NEIGHBOUR_REACH));
    let asked = named(&[picks]);
    let close = |i: usize| picks.iter().filter_map(|p| p.at).any(|q| distance_within(parts[i].1, q, reach) <= reach);
    let near: Vec<usize> = (0..parts.len()).filter(|&i| !parts[i].1.is_mesh() && (asked.contains(&i) || close(i))).collect();
    // (most edge welds end here: no third part beside the picks)
    if near.len() < 3 {
        return None;
    }
    let mut out: Vec<Cap> = Vec::new();
    let mut left: Vec<&Picked> = picks.iter().collect();
    while let Some(&p) = left.first() {
        let stack = Stack::at(parts, &near, p)?;
        stack.sheet_of(parts, p)?;
        // (a face clicked on both sides of a notch names the piece at each click; clicked once it names the stack wherever
        // on it the click lies. `p` itself is always of the stack read at it, so each round leaves fewer)
        let on_it = |q: &Picked| {
            let Some(i) = stack.sheet_of(parts, q) else { return false };
            let clicked_here = |o: &Picked| stack.sheet_of(parts, o) == Some(i) && stack.at_seam(i, o);
            std::ptr::eq(q, p) || stack.at_seam(i, q) || !left.iter().any(|&o| clicked_here(o))
        };
        let (on, rest): (Vec<&Picked>, Vec<&Picked>) = left.iter().copied().partition(|&q| on_it(q));
        left = rest;
        for cap in stack.caps(&stack.seams_named(parts, &on, &asked), width) {
            if !out.iter().any(|c| c.pair() == cap.pair() && same_run(c.seam().path, cap.seam().path)) {
                out.push(cap);
            }
        }
    }
    let pair = out.first()?.pair();
    let two = asked.len() < 3 && out.iter().all(|c| c.over.is_none() && c.pair() == pair);
    (!two).then_some(out)
}

/// Whether two runs are one, whichever end each is read from.
fn same_run([a, b]: [[f64; 3]; 2], [c, d]: [[f64; 3]; 2]) -> bool {
    let near = |p: [f64; 3], q: [f64; 3]| run_length([p, q]) <= TOUCH;
    (near(a, c) && near(b, d)) || (near(a, d) && near(b, c))
}

/// The edge weld of `caps`, each laid as `asked`; runs that meet end to end are one weld.
pub(super) fn weld(s: &WeldSettings, parts: &[(&str, &Body)], caps: &[Cap], asked: &EdgeAsked, level: Level) -> Result<BuiltWeld> {
    let paths: Vec<[[f64; 3]; 2]> = caps.iter().map(|c| c.seam().path).collect();
    let mut told = vec![WeldNotice::PathLength { length: paths.iter().map(|&p| run_length(p)).sum() }];
    // (the lengths are cut from the whole beads: `lengths`)
    row_not_shown(s, &mut told);
    let lay = |side: EdgeSide, caps: &[Cap]| -> Result<Vec<EdgeRun>> {
        let mut runs = Vec::new();
        // (round the sheets' corners the other side's runs meet elsewhere than these)
        let seams = caps.iter().map(|c| c.seam_on(parts, side)).collect::<Result<Vec<FoundJoint>>>()?;
        let paths: Vec<[[f64; 3]; 2]> = seams.iter().map(|j| j.path).collect();
        for ((cap, seam), free) in caps.iter().zip(&seams).zip(free_ends(&paths)) {
            let ends = [0, 1].map(|k| if free[k] { asked.ends[k] } else { EdgeEnd::Square });
            let asked = EdgeAsked { ends, side, ..*asked };
            let laid = match (&cap.sheets[..], cap.over) {
                (_, Some((line, wide))) => {
                    let plates: Vec<EdgePlate> = cap.sheets.iter().map(|&(i, end)| EdgePlate { body: parts[i].1, end }).collect();
                    let asked = EdgeAsked { width: Some(wide), melt: !s.size.contains_key("w"), ..asked };
                    stack_weld(&plates, &cap.seams, line, &asked, s, level)?
                }
                (&[(a, _), (b, _)], None) => edge_weld_found_as([parts[a].1, parts[b].1], cap.seam(), &asked, s, level)?,
                _ => continue,
            };
            runs.extend(laid.into_iter().map(|edge| EdgeRun { edge, path: seam.path, normal: seam.air, arc: None }));
        }
        Ok(runs)
    };
    let runs = if asked.side == EdgeSide::Other { Vec::new() } else { lay(EdgeSide::Arrow, caps)? };
    let mut behind = Vec::new();
    if asked.side != EdgeSide::Arrow {
        let far: Vec<Cap> = caps.iter().flat_map(|cap| cap.behind(parts)).collect();
        behind = far_or_told(s, lay(EdgeSide::Other, &far), &mut told)?;
        if !behind.is_empty() {
            let seams = |caps: &[Cap]| caps.iter().map(|cap| cap.seam().clone()).collect::<Vec<FoundJoint>>();
            told.extend(behind_told(&seams(caps), &seams(&far), asked.side == EdgeSide::Other));
        }
    }
    edge_joined(s, runs, behind, told)
}

/// A sheet of a stack: its part, its end face, and from where to where it stands across.
struct Sheet {
    part: usize,
    end: usize,
    lo: f64,
    hi: f64,
}

/// Sheets standing side by side, their ends flush, read across one place of their joints.
struct Stack {
    at: [f64; 3],
    along: [f64; 3],
    across: [f64; 3],
    /// In order across, two or more.
    sheets: Vec<Sheet>,
    /// The joint between each two, running along `along`.
    seams: Vec<FoundJoint>,
}

impl Stack {
    /// The stack at pick `p`, among the parts `near`: read at the flush joint nearest the click, from
    /// the picked sheet out as far as each stands at a flush joint with the next.
    fn at(parts: &[(&str, &Body)], near: &[usize], p: &Picked) -> Option<Self> {
        let q = p.at?;
        let one = parts[p.part].1;
        let mine = faces_of(one, p);
        let flush = |j: &FoundJoint| j.kind == JointKind::Flush && j.arc.is_none();
        let joint = near
            .iter()
            .filter(|&&o| o != p.part && !boxes_beyond(one, parts[o].1, DEFAULT_REACH_MM))
            .filter_map(|&o| find_joints([one, parts[o].1], DEFAULT_REACH_MM).ok())
            .flatten()
            .filter(|j| flush(j) && mine.contains(&j.faces[0].face))
            .min_by(|a, b| to_segment(q, a.path).total_cmp(&to_segment(q, b.path)))?;
        let along = vunit(vsub(joint.path[1], joint.path[0]))?;
        // beside the click, clear of the run's own ends
        let long = run_length(joint.path);
        let t = dot(vsub(q, joint.path[0]), along).max(0.01 * long).min(0.99 * long);
        let at = vadd(joint.path[0], vscale(along, t));
        let across = super::cross(joint.air, along);
        let mut sheets: Vec<Sheet> = near
            .iter()
            .filter_map(|&part| {
                let (end, [lo, hi]) = sheet_at(parts[part].1, at, along, joint.air).ok()??;
                Some(Sheet { part, end, lo, hi })
            })
            .collect();
        sheets.sort_by(|a, b| a.lo.total_cmp(&b.lo));
        let k = sheets.iter().position(|x| x.part == p.part)?;
        let between = |a: &Sheet, b: &Sheet| {
            let here = vadd(at, vscale(across, a.hi));
            let mut j = find_joints([parts[a.part].1, parts[b.part].1], DEFAULT_REACH_MM)
                .ok()?
                .into_iter()
                .find(|j| flush(j) && j.faces[0].face == a.end && j.faces[1].face == b.end && to_segment(here, j.path) <= TOUCH)?;
            if dot(vsub(j.path[1], j.path[0]), along) < 0.0 {
                j.path.reverse();
                j.gap.reverse();
            }
            Some(j)
        };
        let mut seams: Vec<Option<FoundJoint>> = sheets.windows(2).map(|w| between(&w[0], &w[1])).collect();
        let from = (0..k).rev().take_while(|&i| seams[i].is_some()).last().unwrap_or(k);
        let to = (k..seams.len()).take_while(|&i| seams[i].is_some()).last().map_or(k, |i| i + 1);
        let seams: Vec<FoundJoint> = seams.drain(from..to).flatten().collect();
        let sheets: Vec<Sheet> = sheets.drain(from..=to).collect();
        (!seams.is_empty()).then_some(Self { at, along, across, sheets, seams })
    }

    /// How far along the run `q` lies from where the stack is read.
    fn place(&self, q: [f64; 3]) -> f64 {
        dot(vsub(q, self.at), self.along)
    }

    /// From where to where seam `k` runs.
    fn run(&self, k: usize) -> [f64; 2] {
        self.seams[k].path.map(|q| self.place(q))
    }

    /// The seams beside sheet `i`.
    fn seams_beside(&self, i: usize) -> Vec<usize> {
        [i.checked_sub(1), (i < self.seams.len()).then_some(i)].into_iter().flatten().collect()
    }

    /// The sheet whose end `p` lies on here: a face, or an edge as far along as the sheet's seams run
    /// (past a notch the stack is read again).
    fn sheet_of(&self, parts: &[(&str, &Body)], p: &Picked) -> Option<usize> {
        let faces = faces_of(parts[p.part].1, p);
        let i = self.sheets.iter().position(|x| x.part == p.part && faces.contains(&x.end))?;
        (!p.edge || self.at_seam(i, p)).then_some(i)
    }

    /// Whether `p` lies as far along as one of the seams beside sheet `i` runs.
    fn at_seam(&self, i: usize, p: &Picked) -> bool {
        let Some(t) = p.at.map(|q| self.place(q)) else { return false };
        self.seams_beside(i).into_iter().any(|k| {
            let [from, to] = self.run(k);
            t >= from - TOUCH && t <= to + TOUCH
        })
    }

    /// The seams the picks `on` the stack name: an edge the nearest beside its sheet, one between two
    /// parts picked (`asked`) first; faces every seam from the first sheet picked to the last; one
    /// face alone the nearest beside it, where no edge names one.
    fn seams_named(&self, parts: &[(&str, &Body)], on: &[&Picked], asked: &[usize]) -> Vec<usize> {
        let nearest = |i: usize, p: &Picked| {
            let q = p.at?;
            let beside = self.seams_beside(i);
            let both = |k: &usize| [*k, k + 1].iter().all(|&i| asked.contains(&self.sheets[i].part));
            let some = beside.iter().any(both);
            beside
                .into_iter()
                .filter(|k| !some || both(k))
                .min_by(|&a, &b| to_segment(q, self.seams[a].path).total_cmp(&to_segment(q, self.seams[b].path)))
        };
        let placed = |edge: bool| on.iter().filter(move |p| p.edge == edge).filter_map(move |p| Some((self.sheet_of(parts, p)?, *p)));
        let mut seams: Vec<usize> = placed(true).filter_map(|(i, p)| nearest(i, p)).collect();
        let faces: Vec<(usize, &Picked)> = placed(false).collect();
        let (first, last) = (faces.iter().map(|f| f.0).min(), faces.iter().map(|f| f.0).max());
        if let (Some(first), Some(last)) = (first, last) {
            if first < last {
                seams.extend(first..last);
            } else if !self.seams_beside(first).iter().any(|k| seams.contains(k)) {
                seams.extend(faces.first().and_then(|&(i, p)| nearest(i, p)));
            }
        }
        seams.sort_unstable();
        seams.dedup();
        seams
    }

    /// From where to where the bead on seam `k` alone lies: each sheet melted at most [`EDGE_MELT`] in,
    /// or `width` wide, over sheets further off only where it is wider than the seam's two.
    fn bead(&self, k: usize, width: Option<f64>) -> [f64; 2] {
        let (a, b) = (&self.sheets[k], &self.sheets[k + 1]);
        let Some(w) = width else { return [a.lo.max(a.hi - EDGE_MELT), b.hi.min(b.lo + EDGE_MELT)] };
        let ends = |s: &[Sheet]| s.first().zip(s.last()).map_or([a.lo, b.hi], |(first, last)| [first.lo, last.hi]);
        let [lo, hi] = if w > b.hi - a.lo + TOUCH { ends(&self.sheets) } else { [a.lo, b.hi] };
        if w >= hi - lo {
            return [lo, hi];
        }
        let from = ((a.hi + b.lo - w) / 2.0).max(lo).min(hi - w);
        [from, from + w]
    }

    /// The beads on `seams`: one over the sheets where two would lie on each other (a sheet thinner
    /// than both melt from its two sides), as wide as they are together. A seam that runs on past where
    /// all those sheets stand has a bead of its own there.
    fn caps(&self, seams: &[usize], width: Option<f64>) -> Vec<Cap> {
        let mut groups: Vec<(Vec<usize>, [f64; 2])> = Vec::new();
        for &k in seams {
            let [lo, hi] = self.bead(k, width);
            match groups.last_mut() {
                Some((of, span)) if lo < span[1] - TOUCH => {
                    of.push(k);
                    *span = [span[0].min(lo), span[1].max(hi)];
                }
                _ => groups.push((vec![k], [lo, hi])),
            }
        }
        let mut out = Vec::new();
        for (of, [lo, hi]) in groups {
            let (Some(&first), Some(&last)) = (of.first(), of.last()) else { continue };
            let under = |i: &usize| self.sheets[*i].hi.min(hi) - self.sheets[*i].lo.max(lo) > TOUCH;
            let from = (0..self.sheets.len()).find(under).map_or(first, |i| i.min(first));
            let to = (0..self.sheets.len()).rev().find(under).map_or(last + 1, |i| i.max(last + 1));
            if to - from < 2 {
                out.extend(self.on_seam(first, self.run(first)));
                continue;
            }
            // where all of them stand
            let start = (from..to).map(|k| self.run(k)[0]).fold(f64::NEG_INFINITY, f64::max);
            let end = (from..to).map(|k| self.run(k)[1]).fold(f64::INFINITY, f64::min);
            let line = [start, end].map(|t| vadd(vadd(self.at, vscale(self.along, t)), vscale(self.across, (lo + hi) / 2.0)));
            // (a width past every sheet is told as such)
            let stack = self.sheets[to].hi - self.sheets[from].lo;
            let wide = width.filter(|&w| w > stack).unwrap_or(hi - lo);
            out.push(Cap {
                sheets: self.sheets[from..=to].iter().map(|x| (x.part, x.end)).collect(),
                seams: (from..to).map(|k| self.stretch(k, [start, end])).collect(),
                over: Some((line, wide)),
            });
            for &k in &of {
                let [a, b] = self.run(k);
                out.extend([[a, start], [end, b]].into_iter().filter_map(|rest| self.on_seam(k, rest)));
            }
        }
        out
    }

    /// Seam `k` from `from` to `to` along the run.
    fn stretch(&self, k: usize, [from, to]: [f64; 2]) -> FoundJoint {
        let [a, b] = self.run(k);
        cut(&self.seams[k], [(from - a) / (b - a), (to - a) / (b - a)])
    }

    /// The bead on seam `k` alone from `from` to `to`; `None` where nothing lies between.
    fn on_seam(&self, k: usize, [from, to]: [f64; 2]) -> Option<Cap> {
        let two = [&self.sheets[k], &self.sheets[k + 1]];
        (to - from > TOUCH).then(|| Cap { sheets: two.map(|x| (x.part, x.end)).to_vec(), seams: vec![self.stretch(k, [from, to])], over: None })
    }
}
