//! Which parts touch each other and have no weld between them (#34917, part of W69): a read-only
//! check over the parts as they are now and the design's welds as they stand. A forgotten weld is
//! easy to miss on a design with many parts, and it is missed all the more when an agent placed
//! the welds (`weld.status` says each weld is built, but names no parts a missing weld would
//! join).
//!
//! The joints come from the joint finder ([`solidcraft_feature_weld::weld_joints::find_joints_among`]),
//! the same result picking uses; this check changes nothing about that (Q79: joint finding is part
//! of picking). A pair counts as welded when a bead of a weld that builds joins the two, as the
//! builder says ([`BuiltWeld::joins`](crate::weld_build::BuiltWeld)): the parts named in the weld's
//! picks are not enough, for a pick on one part leaves the builder to find the other, and a pick
//! that makes no bead joins nothing. A pair held only by tack welds is still listed, marked
//! `tacks_only`: tacks hold parts in place for welding, and the finished joint still needs its weld.
//!
//! # Not covered
//!
//! The joints the finder reads today (planar faces, straight edges and flush runs round a bend);
//! a mesh part has no joints and goes to `unchecked`. Whether a weld is long or strong enough is
//! left out. Without `sealed`, a joint line left open on a pair that already has a weld is not
//! listed, because a one-sided fillet is normal.

use std::collections::BTreeSet;

use cad_values::Vec3;
use solidcraft_feature_weld::weld::{WeldPick, WeldRecord, WeldSettings};
use solidcraft_feature_weld::weld_joints::{FoundJoint, JointKind, PickedJoint, find_joints, find_joints_among};
use solidcraft_kernel::Body;

use crate::ModelBody;
use crate::weld_build::WeldJoin;
use crate::weld_follow::{DocumentWeld, WeldStatus, follow_weld};

/// One joint line between two parts with no weld that joins them: what a weld would run along.
#[derive(Debug, Clone, PartialEq)]
pub struct UnweldedJoint {
    /// `"inside_corner"` or `"flush"`, as the joint finder names it.
    pub kind: &'static str,
    /// The run's two ends.
    pub ends: [[f64; 3]; 2],
    /// How long the run is, mm.
    pub length_mm: f64,
    /// The gap across the joint at the two ends; negative where the parts overlap.
    pub gap: [f64; 2],
}

/// A weld of the design that names a listed pair but does not build: its number and where it
/// stands, so a pair whose only weld is lost or failed is not mistaken for a forgotten one.
#[derive(Debug, Clone, PartialEq)]
pub struct PairWeldStatus {
    pub number: u32,
    /// built, no_longer_fits, lost, ambiguous, failed or suppressed.
    pub status: &'static str,
    /// Why, for every status but built.
    pub why: Option<String>,
}

/// A pair of parts with a joint between them and no weld that joins them.
#[derive(Debug, Clone, PartialEq)]
pub struct UnweldedPair {
    /// The two parts' names.
    pub parts: [String; 2],
    /// The joint lines between them.
    pub joints: Vec<UnweldedJoint>,
    /// Welds of the design that name both parts but do not build.
    pub welds: Vec<PairWeldStatus>,
    /// Every weld that builds on this pair is a tack weld: the pair is held for welding, but the
    /// finished joint still needs its weld.
    pub tacks_only: bool,
}

/// A stretch of a joint line between welded parts that no continuous weld covers (`sealed`).
#[derive(Debug, Clone, PartialEq)]
pub struct UnsealedStretch {
    pub parts: [String; 2],
    /// The stretch's two ends.
    pub ends: [[f64; 3]; 2],
    /// How long the stretch is, mm.
    pub length_mm: f64,
    /// The gap across the joint at the stretch's two ends.
    pub gap: [f64; 2],
}

/// A part the joint finder cannot read, with the reason, so an empty `unwelded` list never hides
/// it.
#[derive(Debug, Clone, PartialEq)]
pub struct UncheckedPart {
    pub name: String,
    pub reason: String,
}

/// What `weld.unwelded` reports.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WeldUnwelded {
    /// Each pair of parts with a joint between them and no weld that joins them, including pairs
    /// held only by tack welds.
    pub unwelded: Vec<UnweldedPair>,
    /// The parts held together by welds: each group is one welded piece. More than one group
    /// means the design is not one welded piece yet.
    pub groups: Vec<Vec<String>>,
    /// The parts the joint finder cannot read, with the reason.
    pub unchecked: Vec<UncheckedPart>,
    /// With `sealed`: every stretch of a joint line between welded parts that no continuous weld
    /// covers. Empty without it.
    pub unsealed: Vec<UnsealedStretch>,
}

/// Where a weld stands on the parts as they are now.
struct Followed {
    number: u32,
    status: &'static str,
    why: Option<String>,
    /// The parts each of its beads joins (built only), by their places: two parts welded to a
    /// third by one weld are not welded to each other.
    joins: Vec<BTreeSet<usize>>,
    /// Its beads (built only).
    beads: Vec<Body>,
    /// The parts its picks name, built or not.
    named: BTreeSet<usize>,
    tack: bool,
    settings: WeldSettings,
}

impl Followed {
    /// Whether one of its beads joins parts `i` and `j`.
    fn joins(&self, i: usize, j: usize) -> bool {
        self.joins.iter().any(|parts| parts.contains(&i) && parts.contains(&j))
    }
}

/// Which parts of `parts` touch and have no weld between them. `reach` is how far apart two parts
/// may be and still count as a joint ([`DEFAULT_REACH_MM`] unless the caller gives its own);
/// `excluded` are pairs that are meant to have no weld, matched by name in either order;
/// `selected`, when given, limits the reported pairs and parts; `document` is where the document's
/// own follower puts `welds` ([`follow_document`](crate::weld_follow::follow_document), their
/// settings as it saved them), which alone knows a weld's sketch and what the design leaves out (a
/// sketch in a left-out feature, a part unfolded flat); a weld not among them is followed here. A
/// suppressed weld, by it or by `weld.suppress`'s own flag, counts as not built, so its pair is
/// still listed. The welds are still followed against every part, so a weld that names an
/// unselected part keeps building. Nothing is built on the design: the welds are followed on the
/// parts as they are, in place, and nothing is saved.
pub fn unwelded(
    parts: &[&ModelBody],
    welds: &[WeldRecord],
    reach: f64,
    excluded: &BTreeSet<[String; 2]>,
    selected: Option<&BTreeSet<String>>,
    document: &[DocumentWeld],
    sealed: bool,
) -> Result<WeldUnwelded, String> {
    let excluded: BTreeSet<[String; 2]> = excluded
        .iter()
        .map(|p| {
            let mut pair = p.clone();
            pair.sort();
            pair
        })
        .collect();
    let mut report = WeldUnwelded::default();
    for part in parts {
        if part.body.is_mesh() {
            report.unchecked.push(UncheckedPart { name: part.name.clone(), reason: "a mesh part has no joints".into() });
        }
    }
    let exact: Vec<usize> = (0..parts.len()).filter(|i| !parts[*i].body.is_mesh()).collect();
    let bodies: Vec<_> = exact.iter().map(|&i| &parts[i].body).collect();

    // Where each weld stands on the parts as they are now. A suppressed weld (weld.suppress, W87,
    // or the document's own follower's) is found as it would build, but not built.
    let place = |name: &String| parts.iter().position(|part| part.name == *name);
    let placed = |joins: &[WeldJoin]| -> Vec<BTreeSet<usize>> { joins.iter().map(|join| join.parts.iter().filter_map(place).collect()).collect() };
    let mut followed: Vec<Followed> = Vec::new();
    for weld in welds {
        let (settings, now, built) = match document.iter().find(|w| w.id == weld.id) {
            Some(w) => (weld.settings.clone(), w.status.clone(), w.built.as_ref().map(|b| (placed(&b.joins), b.bodies.clone()))),
            None => {
                let now = follow_weld(&weld.settings, parts);
                (now.settings, now.status, now.built.map(|b| (placed(&b.joins), b.bodies)))
            }
        };
        let (status, why) = if weld.suppressed { ("suppressed", Some(format!("W{} is suppressed", weld.number))) } else { status_text(&now) };
        let (joins, beads) = built.filter(|_| status == "built").unwrap_or_default();
        followed.push(Followed {
            number: weld.number,
            status,
            why,
            joins,
            beads,
            named: picks_parts(&weld.settings, parts),
            tack: weld.settings.weld_type == "tack",
            settings,
        });
    }

    // The joints between each pair of parts, cut where another part stands on the run; a pair the
    // finder cannot read is reported on its own, so the rest still comes back.
    let mut joints: Vec<(usize, usize, PickedJoint)> = Vec::new();
    let mut failed: BTreeSet<usize> = BTreeSet::new();
    let mut reduced: BTreeSet<usize> = BTreeSet::new();
    match find_joints_among(&bodies, reach) {
        Ok(found) => {
            for picked in found {
                let [i, j] = picked.parts;
                joints.push((exact[i], exact[j], picked));
            }
        }
        Err(_) => {
            for (a, &i) in exact.iter().enumerate() {
                for &j in exact.iter().skip(a + 1) {
                    match find_joints([&parts[i].body, &parts[j].body], reach) {
                        Ok(found) => {
                            if !found.is_empty() {
                                reduced.insert(i);
                                reduced.insert(j);
                            }
                            for joint in found {
                                joints.push((i, j, PickedJoint { parts: [0, 1], joint, stretch: None, contact: None }));
                            }
                        }
                        Err(_) => {
                            failed.insert(i);
                            failed.insert(j);
                        }
                    }
                }
            }
            for i in failed {
                if !report.unchecked.iter().any(|u| u.name == parts[i].name) {
                    report.unchecked.push(UncheckedPart { name: parts[i].name.clone(), reason: "the joint finder cannot read this part".into() });
                }
            }
            // The pairwise fallback runs without the other parts clipping the runs, so such a
            // pair is reported as unchecked too: a reduced-coverage reply is never mistaken for a
            // fully inspected one.
            for i in reduced {
                if !report.unchecked.iter().any(|u| u.name == parts[i].name) {
                    report.unchecked.push(UncheckedPart {
                        name: parts[i].name.clone(),
                        reason: "the joints from this part were found without the other parts clipping them".into(),
                    });
                }
            }
        }
    }

    // A part whose joints the finder does not read (a tube's curved faces) and that no joint
    // names: named, so an empty `unwelded` list never hides it.
    let in_joint: BTreeSet<usize> = joints.iter().flat_map(|(i, j, _)| [*i, *j]).collect();
    for &i in &exact {
        if !in_joint.contains(&i)
            && parts[i].body.faces(0.01).is_ok_and(|faces| faces.iter().any(|face| face.plane_normal.is_none()))
            && !report.unchecked.iter().any(|u| u.name == parts[i].name)
        {
            report.unchecked.push(UncheckedPart { name: parts[i].name.clone(), reason: "its curved faces are not checked".into() });
        }
    }

    let excluded_pair = |a: usize, b: usize| {
        let mut pair = [parts[a].name.clone(), parts[b].name.clone()];
        pair.sort();
        excluded.contains(&pair)
    };
    // Pairs with joints and no weld that joins them. Tacks hold a pair for welding but do not
    // join it: a pair held only by tacks is still listed, marked `tacks_only`.
    let mut listed: Vec<UnweldedPair> = Vec::new();
    for (i, j, picked) in &joints {
        if excluded_pair(*i, *j) {
            continue;
        }
        let on_pair: Vec<&Followed> = followed.iter().filter(|w| w.joins(*i, *j)).collect();
        if on_pair.iter().any(|w| !w.tack) {
            continue;
        }
        let line = joint_line(&picked.joint);
        let names = [parts[*i].name.clone(), parts[*j].name.clone()];
        if let Some(entry) = listed.iter_mut().find(|m| m.parts == names) {
            entry.joints.push(line);
            entry.tacks_only |= !on_pair.is_empty();
        } else {
            let welds = followed
                .iter()
                .filter(|w| w.named.contains(i) && w.named.contains(j) && w.status != "built")
                .map(|w| PairWeldStatus { number: w.number, status: w.status, why: w.why.clone() })
                .collect();
            listed.push(UnweldedPair { parts: names, joints: vec![line], welds, tacks_only: !on_pair.is_empty() });
        }
    }
    for pair in &mut listed {
        pair.welds.sort_by_key(|w| w.number);
        pair.welds.dedup_by(|a, b| a.number == b.number);
    }
    report.unwelded = listed;

    // The parts held together by welds: a bead between parts joins them, tacks included (they hold
    // the parts in place).
    let mut parent: Vec<usize> = (0..parts.len()).collect();
    for joined in followed.iter().flat_map(|w| &w.joins) {
        let joined: Vec<usize> = joined.iter().copied().collect();
        for pair in joined.windows(2) {
            let (a, b) = (find(&mut parent, pair[0]), find(&mut parent, pair[1]));
            if a != b {
                parent[a] = b;
            }
        }
    }
    let mut roots: BTreeSet<usize> = BTreeSet::new();
    for i in 0..parts.len() {
        roots.insert(find(&mut parent, i));
    }
    for root in roots {
        let mut group: Vec<String> = (0..parts.len()).filter(|&i| find(&mut parent, i) == root).map(|i| parts[i].name.clone()).collect();
        group.sort();
        report.groups.push(group);
    }

    // With `sealed`: joint lines of welded pairs that no continuous weld closes. A tack, a spot,
    // a stud or an intermittent weld never seals one; a weld closes the line it runs along, the
    // line opposite it across the standing part when it runs the whole way there, and a short
    // end line joining two closed lines (the issue's answer and the review's rule).
    if sealed {
        // Which joint lines the continuous welds close: the lines their beads lie on from end to
        // end, the line opposite such a one across the standing part, and a short end line that
        // joins two closed lines (the front and back of a wall whose one long side is welded).
        let closes_pair = |w: &Followed, i: usize, j: usize| {
            !w.tack && w.settings.spans.is_none() && ["fillet", "butt", "edge"].contains(&w.settings.weld_type.as_str()) && w.joins(i, j)
        };
        let mut closed: Vec<bool> = joints
            .iter()
            .map(|(i, j, picked)| {
                let along: Vec<&Followed> = followed.iter().filter(|w| closes_pair(w, *i, *j)).collect();
                beads_cover(&along, &picked.joint)
            })
            .collect();
        // The line opposite a closed one: the same two parts, parallel to it, no longer than it,
        // with the standing part between the two, and nearer to it than the closed line is long.
        let seeds: Vec<usize> = (0..joints.len()).filter(|&k| closed[k] && joints[k].2.joint.arc.is_none()).collect();
        for &a in &seeds {
            let (ai, aj, ap) = &joints[a];
            for b in 0..joints.len() {
                if closed[b] || b == a {
                    continue;
                }
                let (bi, bj, bp) = &joints[b];
                if (bi, bj) != (ai, aj) || bp.joint.arc.is_some() {
                    continue;
                }
                if let Some(dist) = opposite_line(ap.joint.path, bp.joint.path)
                    && standing_between(ap, bp, dist, (*ai, *aj), parts)
                {
                    closed[b] = true;
                }
            }
        }
        // A short end line that joins two closed lines closes too, and is shorter than both.
        let shut: Vec<usize> = (0..joints.len()).filter(|&k| closed[k] && joints[k].2.joint.arc.is_none()).collect();
        for c in 0..joints.len() {
            if closed[c] || joints[c].2.joint.arc.is_some() {
                continue;
            }
            let ends = joints[c].2.joint.path;
            for (x, &a) in shut.iter().enumerate() {
                for &b in &shut[x + 1..] {
                    if joins_ends(joints[a].2.joint.path, joints[b].2.joint.path, ends)
                        && line_len(ends) + 1e-6 < line_len(joints[a].2.joint.path)
                        && line_len(ends) + 1e-6 < line_len(joints[b].2.joint.path)
                    {
                        closed[c] = true;
                    }
                }
            }
        }
        for (k, (i, j, picked)) in joints.iter().enumerate() {
            if excluded_pair(*i, *j) || closed[k] {
                continue;
            }
            // A pair with no weld that joins it is in `unwelded`, never in `unsealed`.
            if !followed.iter().any(|w| !w.tack && w.joins(*i, *j)) {
                continue;
            }
            let line = joint_line(&picked.joint);
            report.unsealed.push(UnsealedStretch {
                parts: [parts[*i].name.clone(), parts[*j].name.clone()],
                ends: line.ends,
                length_mm: line.length_mm,
                gap: line.gap,
            });
        }
    }

    // The parts named in `selected`, when given: the welds were followed against every part, so
    // only what is reported is cut down.
    if let Some(selected) = selected {
        report.unwelded.retain(|p| p.parts.iter().all(|n| selected.contains(n)));
        report.unchecked.retain(|u| selected.contains(&u.name));
        report.unsealed.retain(|s| s.parts.iter().all(|n| selected.contains(n)));
        for group in &mut report.groups {
            group.retain(|n| selected.contains(n));
        }
        report.groups.retain(|g| !g.is_empty());
    }
    Ok(report)
}

/// The parts the weld's picks name, as indices into `parts`.
fn picks_parts(settings: &WeldSettings, parts: &[&ModelBody]) -> BTreeSet<usize> {
    settings
        .picks
        .values()
        .flatten()
        .filter_map(|pick: &WeldPick| pick.body.as_deref())
        .filter_map(|name| parts.iter().position(|part| part.name == name))
        .collect()
}

/// How far a bead's end may stay short of the joint's (mm): the end of its body, not a gap.
const END_SHORT: f64 = 0.1;
/// How far off the joint's line its bead is looked for (mm), into the open space and back: a
/// builder may set its bead a hair off the line.
const OFF_LINE: f64 = 0.05;
/// The most points of a joint's line that are looked at, and how far apart they are on a shorter
/// one (mm).
const MOST_POINTS: f64 = 100.0;
const POINTS_APART: f64 = 1.0;
/// The shortest gap between two beads that leaves a line open (mm).
const SHORTEST_GAP: f64 = 0.1;

/// Whether the beads of `welds` together lie on the line of `joint` from end to end. The picks do
/// not say it: a pick may be left out, a From/To welds a part of the line, and two lines may have
/// the same two faces (the two feet of a notched wall). A tapered or rounded bead end thins out
/// over the weld's size, so the line may stay open that far at its ends.
///
/// Points along the line are looked at, up to 1/100 of a long line apart; where two that follow
/// each other are in no common bead, so is the place where the one bead gives way to the other
/// ([`no_gap`]). One bead may leave a gap too, round a closed foot where it stops short of its own
/// start: the middle between any two of the beads' corners along the line is looked at as well.
fn beads_cover(welds: &[&Followed], joint: &FoundJoint) -> bool {
    let beads: Vec<&Body> = welds.iter().flat_map(|w| &w.beads).collect();
    if beads.is_empty() {
        return false;
    }
    let length = joint_line(joint).length_mm;
    let shaped = |s: &WeldSettings| s.ends != "square" || s.last_end.as_deref().is_some_and(|end| end != "square");
    let thinned = welds.iter().filter(|w| shaped(&w.settings)).flat_map(|w| w.settings.size.values().copied()).fold(0.0, f64::max);
    let short = END_SHORT.max(thinned).min(0.25 * length);
    // the beads at `along` mm of the line
    let holding = |along: f64| -> Vec<usize> {
        let Some(p) = point_along(joint, along / length) else { return Vec::new() };
        let near =
            [0.0, OFF_LINE, -OFF_LINE].map(|off| Vec3::from([p[0] + joint.air[0] * off, p[1] + joint.air[1] * off, p[2] + joint.air[2] * off]));
        (0..beads.len()).filter(|&i| near.iter().any(|&q| beads[i].contains(q))).collect()
    };
    let steps = ((length - 2.0 * short) / POINTS_APART).ceil().clamp(2.0, MOST_POINTS);
    let mut places: Vec<f64> = (0..=steps as usize).map(|i| short + (length - 2.0 * short) * i as f64 / steps).collect();
    let mut corners: Vec<f64> = beads.iter().flat_map(|bead| corners_along(bead, joint)).filter(|at| (short..=length - short).contains(at)).collect();
    corners.sort_by(f64::total_cmp);
    places.extend(corners.windows(2).filter(|w| w[1] - w[0] > SHORTEST_GAP).map(|w| 0.5 * (w[0] + w[1])));
    places.sort_by(f64::total_cmp);
    let held: Vec<(f64, Vec<usize>)> = places.into_iter().map(|at| (at, holding(at))).collect();
    held.iter().all(|(_, beads)| !beads.is_empty()) && held.windows(2).all(|w| no_gap(&w[0], &w[1], &holding))
}

/// Whether no gap opens between two places of a line, each with the beads that hold it: one bead
/// holds both, or, halving the way between them, every middle is in a bead down to
/// [`SHORTEST_GAP`].
fn no_gap(from: &(f64, Vec<usize>), to: &(f64, Vec<usize>), holding: &impl Fn(f64) -> Vec<usize>) -> bool {
    let apart = |a: &[usize], b: &[usize]| !a.iter().any(|i| b.contains(i));
    let (mut from, mut to) = (from.clone(), to.clone());
    while apart(&from.1, &to.1) && to.0 - from.0 > SHORTEST_GAP {
        let at = 0.5 * (from.0 + to.0);
        let middle = (at, holding(at));
        if middle.1.is_empty() {
            return false;
        }
        if apart(&from.1, &middle.1) {
            // a third bead between the two: both halves are looked at
            if apart(&middle.1, &to.1) && !no_gap(&middle, &to, holding) {
                return false;
            }
            to = middle;
        } else {
            from = middle;
        }
    }
    true
}

/// How far along the straight line of `joint` (mm) each corner of `bead` lies, the ends of its
/// lengths among them. Empty for an arc: no weld round a bend has a From/To.
fn corners_along(bead: &Body, joint: &FoundJoint) -> Vec<f64> {
    let [a, b] = joint.path;
    let length = line_len(joint.path);
    if joint.arc.is_some() || length <= 0.0 {
        return Vec::new();
    }
    let along = |v: Vec3| ((v.x - a[0]) * (b[0] - a[0]) + (v.y - a[1]) * (b[1] - a[1]) + (v.z - a[2]) * (b[2] - a[2])) / length;
    (0..bead.vertex_count()).filter_map(|i| bead.vertex_point(i)).map(along).collect()
}

/// The point `t` of the way along the line of `joint`, 0 its first end and 1 its last. `None` for
/// an arc without an axis.
fn point_along(joint: &FoundJoint, t: f64) -> Option<[f64; 3]> {
    let [a, b] = joint.path;
    match &joint.arc {
        Some(arc) => {
            let turn = solidcraft_kernel::affine::rotation(arc.centre, arc.axis, arc.sweep * t).ok()?;
            Some(solidcraft_kernel::affine::apply_point(&turn, a))
        }
        None => Some([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]),
    }
}

/// The square length of `v`.
fn sq3(v: [f64; 3]) -> f64 {
    v[0] * v[0] + v[1] * v[1] + v[2] * v[2]
}

/// The length of the line `path` runs along.
fn line_len(path: [[f64; 3]; 2]) -> f64 {
    sq3([path[1][0] - path[0][0], path[1][1] - path[0][1], path[1][2] - path[0][2]]).sqrt()
}

/// Whether `p` and `q` are the same point, to a micron.
fn same_point(p: [f64; 3], q: [f64; 3]) -> bool {
    sq3([p[0] - q[0], p[1] - q[1], p[2] - q[2]]) < 1e-12
}

/// Whether the line `c` joins lines `a` and `b`: one end of `c` is an end of `a` and the other
/// an end of `b`, in either order.
fn joins_ends(a: [[f64; 3]; 2], b: [[f64; 3]; 2], c: [[f64; 3]; 2]) -> bool {
    [(0usize, 1usize), (1, 0)]
        .iter()
        .any(|&(x, y)| (same_point(c[x], a[0]) || same_point(c[x], a[1])) && (same_point(c[y], b[0]) || same_point(c[y], b[1])))
}

/// Whether the line `b` is the line opposite the closed line `a`: parallel to it, no longer
/// than it, both its ends falling between `a`'s two ends, and nearer to it than `a` is long.
/// The distance between the two lines, for the nudge into the standing part.
fn opposite_line(a: [[f64; 3]; 2], b: [[f64; 3]; 2]) -> Option<f64> {
    let ad = [a[1][0] - a[0][0], a[1][1] - a[0][1], a[1][2] - a[0][2]];
    let bd = [b[1][0] - b[0][0], b[1][1] - b[0][1], b[1][2] - b[0][2]];
    let cross = [ad[1] * bd[2] - ad[2] * bd[1], ad[2] * bd[0] - ad[0] * bd[2], ad[0] * bd[1] - ad[1] * bd[0]];
    if sq3(cross) > 1e-6 * sq3(ad) * sq3(bd) {
        return None;
    }
    if line_len(b) > line_len(a) + 1e-6 {
        return None;
    }
    let len = sq3(ad).sqrt();
    let dir = [ad[0] / len, ad[1] / len, ad[2] / len];
    // both of `b`'s ends, projected onto the line through `a`, fall between `a`'s two ends
    for end in b {
        let s = (end[0] - a[0][0]) * dir[0] + (end[1] - a[0][1]) * dir[1] + (end[2] - a[0][2]) * dir[2];
        if s < -1e-6 || s > len + 1e-6 {
            return None;
        }
    }
    // the distance between the parallel lines, from `b`'s start to the line through `a`
    let w = [b[0][0] - a[0][0], b[0][1] - a[0][1], b[0][2] - a[0][2]];
    let cross_w = [w[1] * ad[2] - w[2] * ad[1], w[2] * ad[0] - w[0] * ad[2], w[0] * ad[1] - w[1] * ad[0]];
    let dist = sq3(cross_w).sqrt() / len;
    if dist + 1e-6 < len { Some(dist) } else { None }
}

/// Whether a part of the pair stands between the closed line `a` and the line opposite it `b`:
/// the point between the two, nudged into the corner's air by a quarter of the distance between
/// the lines, at most 0.5 mm, is inside the part's material — the standing part of a wall, not
/// the air across a hollow or between two feet.
fn standing_between(a: &PickedJoint, b: &PickedJoint, dist: f64, pair: (usize, usize), parts: &[&ModelBody]) -> bool {
    let [s, e] = a.joint.path;
    let [s2, e2] = b.joint.path;
    let mid = [(s[0] + e[0] + s2[0] + e2[0]) / 4.0, (s[1] + e[1] + s2[1] + e2[1]) / 4.0, (s[2] + e[2] + s2[2] + e2[2]) / 4.0];
    let air = a.joint.air;
    let nudge = (0.25 * dist).min(0.5) / sq3(air).sqrt();
    let p = [mid[0] + air[0] * nudge, mid[1] + air[1] * nudge, mid[2] + air[2] * nudge];
    [pair.0, pair.1].iter().any(|&i| parts[i].body.contains(cad_values::Vec3::from(p)))
}

fn joint_line(joint: &FoundJoint) -> UnweldedJoint {
    let length_mm = match &joint.arc {
        Some(arc) => arc.radius * arc.sweep,
        None => {
            let [a, b] = joint.path;
            (b[0] - a[0]).mul_add(b[0] - a[0], (b[1] - a[1]).mul_add(b[1] - a[1], (b[2] - a[2]) * (b[2] - a[2]))).sqrt()
        }
    };
    UnweldedJoint {
        kind: match joint.kind {
            JointKind::InsideCorner => "inside_corner",
            JointKind::Flush => "flush",
        },
        ends: joint.path,
        length_mm,
        gap: joint.gap,
    }
}

fn status_text(status: &WeldStatus) -> (&'static str, Option<String>) {
    match status {
        WeldStatus::Built => ("built", None),
        WeldStatus::NoLongerFits { why, .. } => ("no_longer_fits", Some(why.clone())),
        WeldStatus::Lost(why) => ("lost", Some(why.clone())),
        WeldStatus::Ambiguous { why, .. } => ("ambiguous", Some(why.clone())),
        WeldStatus::Failed(why) => ("failed", Some(why.clone())),
        WeldStatus::Suppressed(why) => ("suppressed", Some(why.clone())),
    }
}

fn find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

#[cfg(test)]
#[path = "weld_unwelded_tests.rs"]
mod tests;
